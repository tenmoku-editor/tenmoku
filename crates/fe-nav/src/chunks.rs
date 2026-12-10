//! One file cut into searchable chunks: a definition with its doc comment,
//! long ones in overlapping windows, the file's header, and each markdown
//! section, with the search words of each field.

use std::{
    cell::OnceCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    time::SystemTime,
};

use fe_syntax::{
    OutlineItem, OutlineKind, comment_tokens, language_name_for_path, outline, outline_supported,
};

use crate::{
    Skipped,
    extract::{Parsed, is_symbol, outline_skipped, parse_file, symbol_name},
    terms,
};

/// The most chunks a file gives; past it, [`FileChunks::truncated`] is set.
pub const MAX_FILE_CHUNKS: usize = 2_000;

/// A chunk of more rows than this is cut into windows.
const LONG_ROWS: u32 = 80;

/// The rows of a window.
const WINDOW_ROWS: u32 = 60;

/// The rows each window shares with the one before.
const WINDOW_OVERLAP: u32 = 10;

/// The most rows of a header chunk.
const HEADER_ROWS: u32 = 60;

/// How far up a block comment's opening is looked for.
const MAX_BLOCK_COMMENT_ROWS: u32 = 500;

/// The chunks of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChunks {
    /// Relative to the project root.
    pub rel: PathBuf,
    /// The language's name, as [`fe_syntax::Language::name`] gives it.
    pub language: &'static str,
    /// As [`FileSymbols`](crate::FileSymbols)' are.
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// By start: the header first, then each definition or section in the
    /// outline's order, a long one's windows in turn.
    pub chunks: Vec<Chunk>,
    /// Whether chunks past [`MAX_FILE_CHUNKS`], or outline items past
    /// [`fe_syntax::MAX_OUTLINE_ITEMS`], were left out.
    pub truncated: bool,
}

/// One searchable piece of a file.
///
/// Offsets are bytes into the text as the editor loads it, as
/// [`Symbol`](crate::Symbol)'s are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub kind: ChunkKind,
    /// The definition's name, or the heading's text. `None` for a header.
    pub name: Option<String>,
    /// The name of the item the definition or section is nested in, if
    /// any, as [`Symbol::container`](crate::Symbol::container).
    pub container: Option<String>,
    /// The bytes of the chunk, its doc comment included. A window of a long
    /// definition covers only its rows; the first starts at the doc comment.
    pub range: Range<usize>,
    /// The rows of `range`, 0-based, end exclusive.
    pub rows: Range<u32>,
    /// The bytes of the definition's doc comment, if it has one: the
    /// comment rows directly above it, attributes between them and it
    /// skipped, or, in Python, a string that is its body's first statement.
    /// An attribute between two of its comments lies inside it, though its
    /// words are the body's. Every window of a long definition has it,
    /// though it may lie outside the window's range.
    pub doc: Option<Range<usize>>,
    pub words: ChunkWords,
}

/// What a [`Chunk`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChunkKind {
    /// A definition of this kind: one with no function, method or type
    /// inside it, so a method rather than its `impl` or class.
    Definition(OutlineKind),
    /// The rows before the first definition: module docs, imports and
    /// constants.
    Header,
    /// A markdown heading's section, down to the next heading of the same or
    /// a higher level.
    Section,
}

/// The [search words](terms::words) of each field of a [`Chunk`], read
/// once when the file is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChunkWords {
    pub name: Vec<String>,
    pub container: Vec<String>,
    /// Of the doc comment, without attributes between its comments.
    pub doc: Vec<String>,
    /// Of the chunk's text minus the doc's.
    pub body: Vec<String>,
}

/// Reads `root/rel` as [`extract`](crate::extract) does and cuts it into
/// [`Chunk`]s.
///
/// Languages with an outline query are chunked, so markdown gives its
/// sections as well as code its definitions; other files are
/// [`Skipped::Unsupported`]. A file is read, bounded and skipped as
/// [`extract`](crate::extract) describes.
pub fn extract_chunks(root: &Path, rel: &Path) -> Result<FileChunks, Skipped> {
    let root = dunce::canonicalize(root).map_err(|err| Skipped::Unreadable(err.kind()))?;
    extract_chunks_in(&root, rel)
}

/// Whether `rel`'s language, chosen by file name alone, is chunked. Cheap:
/// it reads nothing.
pub(crate) fn chunk_language(rel: &Path) -> bool {
    language_name_for_path(rel).is_some_and(outline_supported)
}

/// [`extract_chunks`] with `root` already canonical, as a build resolves it
/// once.
pub(crate) fn extract_chunks_in(root: &Path, rel: &Path) -> Result<FileChunks, Skipped> {
    let Parsed {
        language,
        syntax,
        text,
        metadata,
    } = parse_file(root, rel, outline_supported, |syntax| {
        syntax.finish(syntax.parse_job().run());
    })?;
    let outline = outline(&syntax).map_err(outline_skipped)?;
    let source = Source::new(text.slice_to_string(0..text.len()), language.name());
    let (chunks, truncated) = source.chunks(&outline.items);
    Ok(FileChunks {
        rel: rel.to_path_buf(),
        language: language.name(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
        chunks,
        truncated: truncated || outline.truncated,
    })
}

/// A file's loaded text, by rows.
struct Source {
    text: String,
    /// The byte where each row starts.
    starts: Vec<usize>,
    language: &'static str,
    /// [`Self::attributes`], found when first asked for.
    attributes: OnceCell<Attributes>,
}

/// The top row of each attribute or decorator construct, by the row it ends
/// on and its top row's indent.
type Attributes = HashMap<(u32, usize), u32>;

/// A chunk before it's windowed and its words are read.
struct Whole {
    kind: ChunkKind,
    name: Option<String>,
    container: Option<String>,
    range: Range<usize>,
    doc: Option<Doc>,
}

/// A doc comment as found.
#[derive(Clone)]
struct Doc {
    /// From its first comment's token to its last comment's end.
    range: Range<usize>,
    /// Attribute rows between its comments, which are code, not doc: sorted
    /// and inside `range`.
    gaps: Vec<Range<usize>>,
}

impl Doc {
    /// The doc's own text: `range` minus `gaps`.
    fn parts(&self) -> Vec<Range<usize>> {
        subtract(&self.range, &self.gaps)
    }
}

impl Source {
    fn new(text: String, language: &'static str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        Self {
            text,
            starts,
            language,
            attributes: OnceCell::new(),
        }
    }

    fn row_count(&self) -> u32 {
        self.starts.len() as u32
    }

    /// The byte where `row` starts, or the text's end past the last row.
    fn row_start(&self, row: u32) -> usize {
        (self.starts.get(row as usize)).map_or(self.text.len(), |&start| start)
    }

    /// The text of `row`, without its line break.
    fn row(&self, row: u32) -> &str {
        let end = self.row_start(row + 1);
        let line = &self.text[self.row_start(row)..end];
        line.strip_suffix('\n').unwrap_or(line)
    }

    /// The row `offset` lies on.
    fn row_of(&self, offset: usize) -> u32 {
        (self.starts.partition_point(|&start| start <= offset) - 1) as u32
    }

    /// The rows `range` touches, end exclusive: a range ending at a row's
    /// start doesn't take that row.
    fn rows_of(&self, range: &Range<usize>) -> Range<u32> {
        let start = self.row_of(range.start);
        let end = self.row_of(range.end);
        let end = if range.end > range.start && self.row_start(end) == range.end {
            end
        } else {
            end + 1
        };
        start..end.max(start + 1)
    }

    /// The file's chunks, and whether some were left out.
    fn chunks(&self, items: &[OutlineItem]) -> (Vec<Chunk>, bool) {
        let mut wholes = Vec::new();
        // Whether each item holds a function, method or type, so it isn't a
        // chunk itself. Pre-order puts children after their parent.
        let mut holds_code = vec![false; items.len()];
        for (index, item) in items.iter().enumerate().rev() {
            if let Some(parent) = item.parent {
                holds_code[parent as usize] |= holds_code[index] || is_code(item.kind);
            }
        }
        let name_of = |item: &OutlineItem| symbol_name(self.language, item.name.trim()).to_owned();
        for (index, item) in items.iter().enumerate() {
            let container = item.parent.map(|parent| name_of(&items[parent as usize]));
            if let OutlineKind::Heading(_) = item.kind {
                wholes.push(Whole {
                    kind: ChunkKind::Section,
                    name: Some(name_of(item)),
                    container,
                    range: item.range.clone(),
                    doc: None,
                });
            } else if is_symbol(item.kind) && !holds_code[index] {
                let above = self.doc_above(item.range.start);
                let start = (above.as_ref()).map_or(item.range.start, |above| above.range.start);
                let doc = self.docstring(item).or(above);
                wholes.push(Whole {
                    kind: ChunkKind::Definition(item.kind),
                    name: Some(name_of(item)),
                    container,
                    range: start..item.range.end,
                    doc,
                });
            }
        }
        let first_row = (wholes.iter().map(|whole| whole.range.start))
            .chain(items.first().map(|item| item.range.start))
            .map(|start| self.row_of(start))
            .min()
            .unwrap_or(self.row_count());
        let header_rows = first_row.min(HEADER_ROWS);
        let mut chunks = Vec::new();
        if (0..header_rows).any(|row| !self.row(row).trim().is_empty()) {
            let header = Whole {
                kind: ChunkKind::Header,
                name: None,
                container: None,
                range: 0..self.row_start(header_rows),
                doc: None,
            };
            chunks.push(self.chunk(&header, header.range.clone()));
        }
        for whole in wholes {
            if !self.push_windows(whole, &mut chunks) {
                return (chunks, true);
            }
        }
        (chunks, false)
    }

    /// Pushes `whole` as one chunk or, past [`LONG_ROWS`], as overlapping
    /// windows of [`WINDOW_ROWS`], each with its name, container and doc.
    /// Stops when `chunks` holds [`MAX_FILE_CHUNKS`], before building any
    /// more, and gives whether all of `whole` fit.
    fn push_windows(&self, whole: Whole, chunks: &mut Vec<Chunk>) -> bool {
        if chunks.len() >= MAX_FILE_CHUNKS {
            return false;
        }
        let rows = self.rows_of(&whole.range);
        if rows.len() as u32 <= LONG_ROWS {
            chunks.push(self.chunk(&whole, whole.range.clone()));
            return true;
        }
        // The fields every window shares, read once.
        let shared = self.chunk(&whole, whole.range.start..whole.range.start);
        let doc_parts = whole.doc.as_ref().map(Doc::parts).unwrap_or_default();
        let mut window_start = rows.start;
        loop {
            if chunks.len() >= MAX_FILE_CHUNKS {
                return false;
            }
            let window_end = (window_start + WINDOW_ROWS).min(rows.end);
            let start = if window_start == rows.start {
                whole.range.start
            } else {
                self.row_start(window_start)
            };
            let end = if window_end == rows.end {
                whole.range.end
            } else {
                self.row_start(window_end)
            };
            let range = start..end;
            chunks.push(Chunk {
                rows: window_start..window_end,
                words: ChunkWords {
                    body: self.words_in(&subtract(&range, &doc_parts)),
                    ..shared.words.clone()
                },
                range,
                ..shared.clone()
            });
            if window_end == rows.end {
                return true;
            }
            window_start += WINDOW_ROWS - WINDOW_OVERLAP;
        }
    }

    /// The chunk of `whole` covering `range`.
    fn chunk(&self, whole: &Whole, range: Range<usize>) -> Chunk {
        let words_of = |text: Option<&str>| {
            let mut words = Vec::new();
            if let Some(text) = text {
                terms::words(text, &mut words);
            }
            words
        };
        let doc_parts = whole.doc.as_ref().map(Doc::parts).unwrap_or_default();
        let words = ChunkWords {
            name: words_of(whole.name.as_deref()),
            container: words_of(whole.container.as_deref()),
            doc: self.words_in(&doc_parts),
            body: self.words_in(&subtract(&range, &doc_parts)),
        };
        Chunk {
            kind: whole.kind,
            name: whole.name.clone(),
            container: whole.container.clone(),
            rows: self.rows_of(&range),
            range,
            doc: whole.doc.as_ref().map(|doc| doc.range.clone()),
            words,
        }
    }

    /// The words of the text of each of `ranges`, in turn.
    fn words_in(&self, ranges: &[Range<usize>]) -> Vec<String> {
        let mut words = Vec::new();
        for range in ranges {
            terms::words(&self.text[range.clone()], &mut words);
        }
        words
    }

    /// The doc comment directly above the item starting at `start`: a run of
    /// line comments or block comments ending on the row above, from its
    /// first token to its last row's end. Attributes and decorators, one
    /// row or several, are skipped over, between the comment and the item
    /// or between its comments.
    fn doc_above(&self, start: usize) -> Option<Doc> {
        let tokens = comment_tokens(self.language)?;
        let mut row = self.row_of(start);
        // A comment indented otherwise ends the body above, as a trailing
        // note in a Python function's last rows.
        let indent = self.indent(row);
        let mut top = None;
        let mut bottom = None;
        let mut gaps = Vec::new();
        // The rows of attributes above the lowest comment, kept as a gap once
        // a comment is found above them.
        let mut pending: Option<Range<u32>> = None;
        while row > 0 {
            row -= 1;
            let line = self.row(row).trim();
            if line.is_empty() {
                break;
            }
            // The attribute is looked for first: one may end in a comment.
            if let Some(&attribute) = self.attributes().get(&(row, indent)) {
                if bottom.is_some() {
                    pending = Some(attribute..pending.map_or(row + 1, |rows| rows.end));
                }
                row = attribute;
                continue;
            }
            let aligned = self.indent(row) == indent;
            let opening = if aligned && tokens.line.is_some_and(|token| line.starts_with(token)) {
                Some(row)
            } else if let Some((open, close)) = tokens.block
                && line.ends_with(close)
            {
                (self.block_opening(row, open, close))
                    .filter(|&opening| self.indent(opening) == indent)
            } else {
                None
            };
            if let Some(opening) = opening {
                if let Some(rows) = pending.take() {
                    gaps.push(self.row_start(rows.start)..self.row_start(rows.end));
                }
                top = Some(opening);
                bottom.get_or_insert(row);
                row = opening;
                continue;
            }
            break;
        }
        let (top, bottom) = (top?, bottom?);
        let from = self.row_start(top) + self.indent(top);
        let to = self.row_start(bottom) + self.row(bottom).trim_end().len();
        gaps.reverse();
        Some(Doc {
            range: from..to,
            gaps,
        })
    }

    /// The bytes of `row`'s leading whitespace.
    fn indent(&self, row: u32) -> usize {
        let line = self.row(row);
        line.len() - line.trim_start().len()
    }

    /// The row a block comment ending on `row` opens on: the nearest one
    /// at or above it whose text starts with `open`, with no other `close`
    /// between.
    fn block_opening(&self, row: u32, open: &str, close: &str) -> Option<u32> {
        let line = self.row(row).trim();
        if line.starts_with(open) && line.len() >= open.len() + close.len() {
            return Some(row);
        }
        let lowest = row.saturating_sub(MAX_BLOCK_COMMENT_ROWS);
        for above in (lowest..row).rev() {
            let line = self.row(above).trim();
            if let Some(inner) = line.strip_prefix(open) {
                return (!inner.contains(close)).then_some(above);
            }
            if line.contains(close) {
                return None;
            }
        }
        None
    }

    /// Every attribute or decorator construct, such as `#[derive(Debug)]`,
    /// `@property` or a `@route(…)` over several rows, blank rows and
    /// comments among them, found in one pass down the file.
    fn attributes(&self) -> &Attributes {
        self.attributes.get_or_init(|| {
            let mut found = Attributes::new();
            // Bounds the whole pass on a file of brackets that never close,
            // each of which is otherwise followed to the end.
            let mut budget = self.text.len() * 4 + 64 * 1024;
            for row in 0..self.row_count() {
                let indent = self.indent(row);
                let from = self.row_start(row) + indent;
                if !self.opens_attribute(&self.text[from..]) {
                    continue;
                }
                let rest = &self.text[from..self.text.floor_char_boundary(from + budget)];
                let (end, read) = self.attributes_end(rest);
                budget = budget.saturating_sub(read);
                if let Some(end) = end {
                    // A later top, so a nearer one, replaces an earlier.
                    found.insert((self.row_of(from + end - 1), indent), row);
                }
            }
            found
        })
    }

    fn opens_attribute(&self, text: &str) -> bool {
        // `#[` is a comment where `#` starts one, as in Python.
        let hash = comment_tokens(self.language).and_then(|tokens| tokens.line) == Some("#");
        (!hash && text.starts_with("#["))
            || text.starts_with('@')
            || (self.language == "csharp" && text.starts_with('['))
    }

    /// Where the attributes `text` starts with end, if nothing but comments
    /// follows them on their last row: the attributes themselves and any
    /// more beginning on that row. Also gives the bytes read.
    fn attributes_end(&self, text: &str) -> (Option<usize>, usize) {
        let mut at = 0;
        loop {
            let Some(end) = self.attribute_end(&text[at..]) else {
                return (None, text.len());
            };
            at += end;
            let end = at;
            // Past the rest of the row: blanks and comments.
            loop {
                at = text.len() - text[at..].trim_start_matches([' ', '\t']).len();
                match self.comment_end(text, at) {
                    Some(after) => at = after,
                    None => break,
                }
            }
            if at == text.len() || text[at..].starts_with('\n') {
                // A block comment may carry the construct over more rows.
                let last = text[..at].trim_end().len().max(end);
                return (Some(last), at);
            }
            if !self.opens_attribute(&text[at..]) {
                return (None, at);
            }
        }
    }

    /// The byte past the comment starting at `at` in `text`, a line
    /// comment's line break left out. An unclosed block comment runs to the
    /// end.
    fn comment_end(&self, text: &str, at: usize) -> Option<usize> {
        let tokens = comment_tokens(self.language)?;
        let rest = &text[at..];
        if let Some((open, close)) = tokens.block
            && let Some(inner) = rest.strip_prefix(open)
        {
            let len = (inner.find(close)).map_or(rest.len(), |n| open.len() + n + close.len());
            return Some(at + len);
        }
        let line = tokens.line.is_some_and(|token| rest.starts_with(token));
        line.then(|| at + rest.find('\n').unwrap_or(rest.len()))
    }

    /// The end of the attribute or decorator `text` starts with: `#[…]`,
    /// C#'s `[…]`, or `@name`, `@a.b` or `@name(…)`, with brackets matched
    /// outside strings.
    fn attribute_end(&self, text: &str) -> Option<usize> {
        let bytes = text.as_bytes();
        if text.starts_with("#[") {
            return self.matching_close(text, 1);
        }
        if self.language == "csharp" && text.starts_with('[') {
            return self.matching_close(text, 0);
        }
        if !text.starts_with('@') {
            return None;
        }
        let name = 1 + text[1..]
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(text.len() - 1);
        if name == 1 {
            return None;
        }
        match bytes.get(name) {
            Some(b'(') => self.matching_close(text, name),
            _ => Some(name),
        }
    }

    /// The byte past the bracket that closes the one at `open` in `text`,
    /// skipping comments, double-quoted strings and, outside Rust,
    /// single-quoted ones.
    fn matching_close(&self, text: &str, open: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let mut depth = 0usize;
        let mut at = open;
        while at < bytes.len() {
            // A multi-byte character starts no comment token.
            if text.is_char_boundary(at)
                && let Some(after) = self.comment_end(text, at)
            {
                at = after;
                continue;
            }
            match bytes[at] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(at + 1);
                    }
                }
                quote @ (b'"' | b'\'') if quote == b'"' || self.language != "rust" => {
                    at += 1;
                    while at < bytes.len() && bytes[at] != quote {
                        at += if bytes[at] == b'\\' { 2 } else { 1 };
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// A Python function's or class's docstring: a string literal, or
    /// adjacent ones, that is the whole of its body's first statement, as
    /// Python reads it, parentheses around it and backslash continuations
    /// included. Comments and line breaks before it are skipped, and it may
    /// follow the header's colon on the same row. Comments between its
    /// literals are gaps in it.
    fn docstring(&self, item: &OutlineItem) -> Option<Doc> {
        if self.language != "python"
            || !matches!(
                item.kind,
                OutlineKind::Function | OutlineKind::Method | OutlineKind::Class
            )
        {
            return None;
        }
        let bytes = self.text.as_bytes();
        let end = item.range.end.min(bytes.len());
        // The header ends at the first colon outside brackets, strings and
        // comments after the name.
        let mut at = item.name_range.end;
        let mut depth = 0i32;
        loop {
            match *bytes.get(at).filter(|_| at < end)? {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'#' => {
                    at = self.skip_comment(at, end);
                    continue;
                }
                b'"' | b'\'' => {
                    at = python_string_end(bytes, at, end)?;
                    continue;
                }
                b':' if depth == 0 => break,
                _ => {}
            }
            at += 1;
        }
        // The first statement: past blanks, comments and continuations, and
        // the parentheses it opens with.
        let mut comments = Vec::new();
        at = self.skip_blank(at + 1, end, true, &mut comments);
        let mut parens = 0;
        while at < end && bytes[at] == b'(' {
            parens += 1;
            at = self.skip_blank(at + 1, end, true, &mut comments);
        }
        let start = at;
        let mut stop = python_docstring_part(bytes, at, end)?;
        // Adjacent literals make one string; inside parentheses they may be
        // on rows of their own.
        let mut gaps = Vec::new();
        loop {
            comments.clear();
            let next = self.skip_blank(stop, end, parens > 0, &mut comments);
            let Some(part_end) = python_docstring_part(bytes, next, end) else {
                break;
            };
            stop = part_end;
            gaps.append(&mut comments);
        }
        // Nothing else may follow in the statement.
        let mut after = stop;
        for _ in 0..parens {
            after = self.skip_blank(after, end, true, &mut comments);
            if after >= end || bytes[after] != b')' {
                return None;
            }
            after += 1;
        }
        after = self.skip_blank(after, end, false, &mut comments);
        (after >= end || matches!(bytes[after], b'\n' | b'#' | b';')).then_some(Doc {
            range: start..stop,
            gaps,
        })
    }

    /// The byte past the Python blanks and backslash continuations at `at`
    /// and, when `lines` (before a statement or inside parentheses), line
    /// breaks and comments, which are added to `comments`.
    fn skip_blank(
        &self,
        mut at: usize,
        end: usize,
        lines: bool,
        comments: &mut Vec<Range<usize>>,
    ) -> usize {
        let bytes = self.text.as_bytes();
        while at < end {
            match bytes[at] {
                b' ' | b'\t' | b'\x0c' => at += 1,
                b'\\' if bytes.get(at + 1) == Some(&b'\n') => at += 2,
                b'\n' if lines => at += 1,
                b'#' if lines => {
                    let stop = self.skip_comment(at, end);
                    comments.push(at..stop);
                    at = stop;
                }
                _ => break,
            }
        }
        at
    }

    /// The line break ending the comment at `at`, or `end`.
    fn skip_comment(&self, at: usize, end: usize) -> usize {
        (self.text[at..end].find('\n')).map_or(end, |n| at + n)
    }
}

/// The end of a string literal that may be part of a docstring, starting
/// at `at`: plain, `r` or `u`, not `f` or `b`, which aren't docstrings.
fn python_docstring_part(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    let quote = match bytes.get(at)? {
        b'r' | b'R' | b'u' | b'U' => at + 1,
        _ => at,
    };
    matches!(bytes.get(quote)?, b'"' | b'\'')
        .then(|| python_string_end(bytes, quote, end))
        .flatten()
}

/// The byte past the end of the Python string literal whose opening quote
/// is at `at`, single or triple, a backslash escaping the next byte; `None`
/// if it doesn't close before `end`, or a single-quoted one before its row
/// ends.
fn python_string_end(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    let quote = bytes[at];
    let triple = bytes[at..end.max(at)].starts_with(&[quote; 3]);
    let mut i = at + if triple { 3 } else { 1 };
    while i < end {
        match bytes[i] {
            b'\\' => i += 2,
            byte if byte == quote => {
                if !triple {
                    return Some(i + 1);
                }
                if bytes[i..end].starts_with(&[quote; 3]) {
                    return Some(i + 3);
                }
                i += 1;
            }
            b'\n' if !triple => return None,
            _ => i += 1,
        }
    }
    None
}

/// `range` minus `holes`, which are sorted and don't overlap: the pieces
/// left, in order.
fn subtract(range: &Range<usize>, holes: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    let mut from = range.start;
    for hole in holes {
        let (start, end) = (hole.start.max(range.start), hole.end.min(range.end));
        if start >= end {
            continue;
        }
        if from < start {
            pieces.push(from..start);
        }
        from = from.max(end);
    }
    if from < range.end {
        pieces.push(from..range.end);
    }
    pieces
}

/// Whether an item of this kind is a function, method or type, which makes
/// the item it's nested in a container rather than a chunk.
fn is_code(kind: OutlineKind) -> bool {
    matches!(
        kind,
        OutlineKind::Function
            | OutlineKind::Method
            | OutlineKind::Class
            | OutlineKind::Struct
            | OutlineKind::Enum
            | OutlineKind::Interface
            | OutlineKind::Trait
            | OutlineKind::Impl
            | OutlineKind::Type
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of the doc of the chunk named `name` in `source`.
    fn doc(file: &str, source: &str, name: &str) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(file), source).unwrap();
        let chunks = extract_chunks(dir.path(), Path::new(file)).unwrap().chunks;
        let chunk = (chunks.iter())
            .find(|chunk| chunk.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no {name} in {chunks:?}"));
        chunk.doc.clone().map(|doc| source[doc].to_owned())
    }

    #[test]
    fn parenthesized_and_continued_docstrings() {
        for (body, expected) in [
            ("(\"Doc.\")", Some("\"Doc.\"")),
            (
                "(  # why\n        \"One \"\n        \"two.\"\n    )",
                Some("\"One \"\n        \"two.\""),
            ),
            ("((\"Doc.\"))  # end", Some("\"Doc.\"")),
            (
                "\"One \" \\\n    \"two.\"",
                Some("\"One \" \\\n    \"two.\""),
            ),
            ("(\"Not.\",)", None),
            ("(\"Not.\").strip()", None),
            ("(\"Not.\") + x", None),
            ("\"Not.\" \\\n    % x", None),
        ] {
            let source = format!("def f(x):\n    {body}\n    return x\n");
            assert_eq!(doc("a.py", &source, "f").as_deref(), expected, "{body}");
        }
    }

    #[test]
    fn long_or_spaced_attributes_keep_the_doc() {
        let rows = "    a,\n".repeat(80);
        for attribute in [
            format!("#[cfg(any(\n{rows}))]"),
            "#[cfg(any(\n    a,\n\n    b,\n))]".to_owned(),
            "#[cfg(any( // )]\n    a, /* ] */\n))] // (".to_owned(),
            "#[inline] /* a\n note */".to_owned(),
            "#[inline] #[cfg(any(\n    a\n))]".to_owned(),
        ] {
            let source = format!("/// Doc.\n{attribute}\nfn f() {{}}\n");
            assert_eq!(
                doc("a.rs", &source, "f").as_deref(),
                Some("/// Doc."),
                "{attribute}"
            );
        }
        let source = "# Doc.\n@route(\n\n    # )\n    \"/\",\n)\ndef f():\n    pass\n";
        assert_eq!(doc("a.py", source, "f").as_deref(), Some("# Doc."));
        let source = "#[1]\ndef f():\n    pass\n";
        assert_eq!(doc("a.py", source, "f").as_deref(), Some("#[1]"));
    }

    #[test]
    fn a_commented_attribute_does_not_swallow_code() {
        let source = "/// Of X.\n#[cfg(unix)] // only\nconst X: u8 = 0;\n#[inline]\nfn f() {}\n";
        assert_eq!(doc("a.rs", source, "f"), None);
    }

    #[test]
    fn brackets_that_never_close_are_bounded() {
        let source = format!("{}fn f() {{}}\n", "#[a(\n".repeat(20_000));
        let source = Source::new(source, "rust");
        assert!(source.attributes().is_empty());
    }
}
