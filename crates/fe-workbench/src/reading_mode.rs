//! Reading mode (`editor.toggle_reading_mode`, the palette's and the View
//! menu's Toggle Reading Mode, no default key): one editor shows its file
//! for reading, until the command runs again.
//!
//! - The text is read-only ([`EditorView::set_read_only`], which also ends
//!   a vim insert session). Typed keys do nothing, and the first says so in
//!   the status bar, naming the key that leaves; vim's motions, selection,
//!   copy, search and go-to-line still work. The status bar shows `Reading`
//!   while the editor is the active item.
//! - Each doc comment is rendered as Markdown in place ([`analyse`]): its
//!   rows fold behind their first, and a [`HostBlockKind::Reserve`] block
//!   above that row carries the rendered comment, which the pane draws over
//!   the block's rows as it draws a peek ([`layer`]). No fold hides its
//!   first row, so the comment is drawn over that too ([`fit`]), until the
//!   caret moves onto the row: then the source shows below it. One that
//!   shares a row with code has just its own text there covered. The comment
//!   takes as many rows as it renders in at the text's width, up to
//!   [`MAX_ROWS`] with a `… more` that shows it whole; it's measured again
//!   each frame it shows, so a new width or font refits it. A click on it
//!   puts the caret on the comment's first row; a double click, or one with
//!   the platform key held, leaves reading mode there. A link to a heading
//!   scrolls to it.
//! - The file's leading licence or header comment, if it's long enough, and
//!   its first run of imports that is fold to their first row.
//! - Edits made while reading (a reload from disk, an agent's, a rename
//!   from another view) rebuild the blocks and folds once they've been
//!   quiet for the Markdown preview's [`DELAY`]. A fold the user opened by
//!   hand while reading stays open. A file over [`LARGE_BYTES`], or with
//!   over [`LARGE_DOCS`] doc comments, renders only those in view, rebuilt
//!   as it scrolls, by the user or the host, from the analysis already made.
//!   One too long for its language to parse whole has no syntax tree: it
//!   reads, read-only, with nothing rendered or folded, and the status bar
//!   says why (follow-up T921).
//! - Leaving puts the editor back as it was: read-only only if it was, the
//!   caret and scroll as they were (unless the text changed meanwhile), and
//!   the folds the user had, reading mode's taken out: those there before,
//!   closed again if opened while reading, and those made since.
//!
//! It isn't kept in saved layouts. It doesn't apply in a Markdown file
//! (Toggle Preview shows it rendered), a diff's side or a peek's editor: the
//! command says so in a toast there, as it does in a hex or image viewer
//! and the viewer of a file too large to edit. A language not in
//! [`LANGUAGES`] reads with nothing rendered or folded.

use std::{
    collections::{HashMap, HashSet},
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use fe_buffer::{Anchor, Version};
use fe_editor::{EditorModel, SelectionState};
use fe_gpui::{EditorView, HostBlock, HostBlockKind, commands::EditorViewEvent};
use fe_markdown::{Document, LinkTarget};
use fe_markdown_view::{ElementOptions, LinkHandler, MarkdownStyle, document_element};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Entity, EntityId, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    canvas, div, point, px, size,
};
use kiln_l10n::{tr, verbatim};
use tree_sitter::{Node, Tree};

use crate::{
    Pane, StatusBar, StatusItem, StatusSide, Workbench, pane_toolbar,
    workbench::toast::{self, Toast},
    workbench_commands::markdown_preview::{self, DELAY, is_markdown},
};

/// The command, in the editor's context, and in a hex or image viewer's,
/// to say why it doesn't apply there.
pub(crate) const TOGGLE: &str = "editor.toggle_reading_mode";

/// The languages whose doc comments render and whose header and imports
/// fold, by fe-syntax name. Any other reads with nothing done to it.
pub(crate) const LANGUAGES: [&str; 5] = ["rust", "python", "javascript", "typescript", "tsx"];

/// The most rows a rendered doc comment takes before its `… more`.
pub(crate) const MAX_ROWS: u32 = 40;

/// A file this long or longer renders only the doc comments in view.
pub(crate) const LARGE_BYTES: usize = 1 << 20;

/// A file with more doc comments than this renders only those in view.
pub(crate) const LARGE_DOCS: usize = 2_000;

/// How many builds in a row a large file's view, unmoved, may take for the
/// doc comments rendered to be those in it.
const RECONCILE_BUILDS: u32 = 6;

/// A header comment or a run of imports folds from this many rows.
pub(crate) const BOILERPLATE_ROWS: u32 = 3;

/// The high half of reading mode's block ids among an editor's host
/// blocks: `read`. The low half is the doc comment's index.
const BLOCK_TAG: u64 = 0x7265_6164;

/// The status bar's `Reading` item.
pub(crate) const READING_ITEM: &str = verbatim!("reading_mode");

/// The status bar's note that typed keys do nothing.
pub(crate) const KEYS_ITEM: &str = verbatim!("reading_mode_keys");

/// How long the note that typed keys do nothing shows.
const KEYS_SHOWN: Duration = Duration::from_secs(4);

/// How many times a build waits [`DELAY`] for the editor's language and
/// parse before giving up until the next edit.
const PARSE_TRIES: u32 = 20;

/// How many frames a large file's view is held on its text for, at most, as
/// its newly rendered comments are measured.
const KEEP_FRAMES: u32 = 6;

/// How vim's message for an edit it refused starts, in every language.
const VIM_E21: &str = verbatim!("E21:");

/// Space either side of a rendered comment.
const INSET: Pixels = px(8.);

// The doc comments, header and imports of a parsed file.

/// A doc comment: its rows in the text, and its text as Markdown, the
/// comment's decoration taken off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocComment {
    pub(crate) rows: RangeInclusive<u32>,
    /// Its text's bytes, from its first row's indent to its last's end.
    pub(crate) bytes: Range<usize>,
    /// Whether code comes before it on its first row, and after it on its
    /// last.
    pub(crate) before: bool,
    pub(crate) after: bool,
    pub(crate) markdown: String,
}

impl DocComment {
    /// The comment on `rows`, `bytes` of `text`.
    fn new(rows: RangeInclusive<u32>, bytes: Range<usize>, text: &str, markdown: String) -> Self {
        let within = text.get(bytes.clone()).unwrap_or_default();
        let end = bytes.start + within.trim_end().len();
        let blank = |part: Option<&str>| part.unwrap_or_default().trim().is_empty();
        let after = text.get(end..).unwrap_or_default();
        DocComment {
            rows,
            before: code_before(bytes.start, text),
            after: !blank(after.split('\n').next()),
            bytes: bytes.start..end,
            markdown,
        }
    }
}

/// What reading mode does to a file: [`analyse`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Analysis {
    pub(crate) docs: Vec<DocComment>,
    /// The leading licence or header comment, to fold.
    pub(crate) header: Option<RangeInclusive<u32>>,
    /// The first run of imports, to fold.
    pub(crate) imports: Option<RangeInclusive<u32>>,
}

impl Analysis {
    /// The rows to fold: each doc comment's ([`doc_fold`]), the header's and
    /// the imports'. One row has nothing to fold.
    pub(crate) fn folds(&self) -> Vec<RangeInclusive<u32>> {
        let docs = (self.docs.iter())
            .map(|doc| *doc.rows.start()..=doc_fold(*doc.rows.start(), *doc.rows.end(), doc.after));
        (docs.chain(self.header.clone()).chain(self.imports.clone()))
            .filter(|rows| rows.end() > rows.start())
            .collect()
    }
}

/// The doc comments, header comment and imports of `text`, parsed into
/// `tree` as `language`, one of [`LANGUAGES`]; nothing for another.
///
/// They're found by the tree's nodes. Rust's `///` and `//!` runs and its
/// `/** */` and `/*! */` comments are the ones rustdoc reads (the comment
/// nodes the `rustdoc` injection takes, by their markers); a Python
/// docstring is a string statement first in a module, class or function
/// body; a JavaScript or TypeScript one is a `/** */` comment.
pub(crate) fn analyse(language: &str, tree: &Tree, text: &str) -> Analysis {
    if !LANGUAGES.contains(&language) {
        return Analysis::default();
    }
    let root = tree.root_node();
    let mut docs = match language {
        "rust" => rust_docs(root, text),
        "python" => python_docs(root, text),
        _ => block_docs(root, text, "comment"),
    };
    // In order: those in view are found by row.
    docs.sort_by_key(|doc| *doc.rows.start());
    Analysis {
        docs,
        header: header(language, root, text),
        imports: imports(language, root, text),
    }
}

/// `node`'s text in `text`.
fn text_of<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    text.get(node.byte_range()).unwrap_or_default()
}

/// The rows `node` spans: one ending at the start of a row ends on the row
/// before.
fn rows_of(node: Node<'_>) -> RangeInclusive<u32> {
    let (start, end) = (node.start_position(), node.end_position());
    let last = match end.column == 0 && end.row > start.row {
        true => end.row - 1,
        false => end.row,
    };
    start.row as u32..=last as u32
}

/// Whether code comes before byte `at` of `text` on its row.
fn code_before(at: usize, text: &str) -> bool {
    let before = text.get(..at).unwrap_or_default();
    !before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .trim()
        .is_empty()
}

/// The last row of the fold that hides a doc comment on rows `first` to
/// `last`: not its last row, with code `after` it there.
fn doc_fold(first: u32, last: u32, after: bool) -> u32 {
    match after {
        true => last.saturating_sub(1).max(first),
        false => last,
    }
}

/// Every node under `root`, `root` too, in order.
fn each_node<'t>(root: Node<'t>, mut visit: impl FnMut(Node<'t>)) {
    let mut cursor = root.walk();
    loop {
        visit(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// How a Rust comment's text marks it as rustdoc's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RustDoc {
    /// `///`, not `////`.
    Outer,
    /// `//!`.
    Inner,
    /// `/** */`, not `/***` or `/**/`, or `/*! */`.
    Block,
}

fn rust_doc(kind: &str, comment: &str) -> Option<RustDoc> {
    match kind {
        "line_comment" if comment.starts_with("///") && !comment.starts_with("////") => {
            Some(RustDoc::Outer)
        }
        "line_comment" if comment.starts_with("//!") => Some(RustDoc::Inner),
        "block_comment" if is_block_doc(comment) || comment.starts_with("/*!") => {
            Some(RustDoc::Block)
        }
        _ => None,
    }
}

/// Whether `comment` is a `/** */` doc comment, not `/***` or `/**/`.
fn is_block_doc(comment: &str) -> bool {
    comment.starts_with("/**") && !comment.starts_with("/***") && comment != "/**/"
}

/// Rust's doc comments: a run of `///` lines on rows one after another is
/// one comment, as is a run of `//!` lines, and each block one. A line
/// comment after code on its row starts a run, never joins one: the run's
/// fold hides the rows after its first, which then hold nothing else.
fn rust_docs(root: Node<'_>, text: &str) -> Vec<DocComment> {
    let mut docs = Vec::new();
    // The run of line comments being read: its kind, rows, bytes and lines.
    type Run<'a> = (RustDoc, RangeInclusive<u32>, Range<usize>, Vec<&'a str>);
    let mut run: Option<Run<'_>> = None;
    let end_run = |run: &mut Option<Run<'_>>, docs: &mut Vec<DocComment>| {
        if let Some((_, rows, bytes, lines)) = run.take() {
            docs.push(DocComment::new(
                rows,
                bytes,
                text,
                line_doc_markdown(&lines),
            ));
        }
    };
    each_node(root, |node| {
        let comment = text_of(node, text);
        let Some(doc) = rust_doc(node.kind(), comment) else {
            return;
        };
        let rows = rows_of(node);
        if doc == RustDoc::Block {
            end_run(&mut run, &mut docs);
            let markdown = block_doc_markdown(comment);
            docs.push(DocComment::new(rows, node.byte_range(), text, markdown));
            return;
        }
        let line = comment.lines().next().unwrap_or_default();
        match &mut run {
            Some((kind, run_rows, bytes, lines))
                if *kind == doc
                    && *rows.start() == run_rows.end() + 1
                    && !code_before(node.start_byte(), text) =>
            {
                *run_rows = *run_rows.start()..=*rows.end();
                bytes.end = node.end_byte();
                lines.push(line);
            }
            _ => {
                end_run(&mut run, &mut docs);
                run = Some((doc, rows, node.byte_range(), vec![line]));
            }
        }
    });
    end_run(&mut run, &mut docs);
    docs.sort_by_key(|doc| *doc.rows.start());
    docs
}

/// The `/** */` comments of `kind` under `root`, as JavaScript and
/// TypeScript write doc comments.
fn block_docs(root: Node<'_>, text: &str, kind: &str) -> Vec<DocComment> {
    let mut docs = Vec::new();
    each_node(root, |node| {
        let comment = text_of(node, text);
        if node.kind() == kind && is_block_doc(comment) {
            let markdown = block_doc_markdown(comment);
            docs.push(DocComment::new(
                rows_of(node),
                node.byte_range(),
                text,
                markdown,
            ));
        }
    });
    docs
}

/// Python's docstrings: the string statement first in the module and in
/// each class and function body.
fn python_docs(root: Node<'_>, text: &str) -> Vec<DocComment> {
    let mut docs = Vec::new();
    let take = |body: Node<'_>, docs: &mut Vec<DocComment>| {
        if let Some(doc) = docstring(body, text) {
            docs.push(doc);
        }
    };
    take(root, &mut docs);
    each_node(root, |node| {
        if matches!(node.kind(), "class_definition" | "function_definition")
            && let Some(body) = node.child_by_field_name("body")
        {
            take(body, &mut docs);
        }
    });
    docs.sort_by_key(|doc| *doc.rows.start());
    docs
}

/// The docstring of `body`, a module or a block: its first statement, past
/// any comments, if that's a string alone.
fn docstring(body: Node<'_>, text: &str) -> Option<DocComment> {
    let mut cursor = body.walk();
    let first = (body.named_children(&mut cursor)).find(|node| node.kind() != "comment")?;
    if first.kind() != "expression_statement" || first.named_child_count() != 1 {
        return None;
    }
    let mut string = first.named_child(0)?;
    while string.kind() == "parenthesized_expression" && string.named_child_count() == 1 {
        string = string.named_child(0)?;
    }
    let parts = match string.kind() {
        "string" => vec![text_of(string, text)],
        "concatenated_string" => {
            let mut cursor = string.walk();
            (string.named_children(&mut cursor))
                .filter(|part| part.kind() == "string")
                .map(|part| text_of(part, text))
                .collect()
        }
        _ => return None,
    };
    let markdown = docstring_markdown(&parts)?;
    Some(DocComment::new(
        rows_of(first),
        first.byte_range(),
        text,
        markdown,
    ))
}

/// The Markdown of a run of `///` or `//!` lines: each line less its
/// marker and one space after it.
pub(crate) fn line_doc_markdown(lines: &[&str]) -> String {
    let stripped: Vec<&str> = (lines.iter())
        .map(|line| {
            let line = line.trim_start().trim_end_matches(['\r', '\n']);
            let line = (line.strip_prefix("///"))
                .or_else(|| line.strip_prefix("//!"))
                .unwrap_or(line);
            line.strip_prefix(' ').unwrap_or(line)
        })
        .collect();
    trim_blank_lines(&stripped)
}

/// The Markdown of a `/** */` or `/*! */` comment: less its delimiters,
/// and each line less the ` * ` that may start it, or else the lines'
/// common indent.
pub(crate) fn block_doc_markdown(comment: &str) -> String {
    let body = (comment.strip_prefix("/**"))
        .or_else(|| comment.strip_prefix("/*!"))
        .unwrap_or(comment);
    let body = body.strip_suffix("*/").unwrap_or(body);
    let lines: Vec<&str> = body
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let Some((first, rest)) = lines.split_first() else {
        return String::new();
    };
    let starred = (rest.iter())
        .filter(|line| !line.trim().is_empty())
        .all(|line| line.trim_start().starts_with('*'));
    let mut out = vec![first.strip_prefix(' ').unwrap_or(first).trim_end()];
    if starred {
        out.extend(rest.iter().map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix('*').unwrap_or(line);
            line.strip_prefix(' ').unwrap_or(line).trim_end()
        }));
    } else {
        let indent = common_indent(rest);
        out.extend(
            rest.iter()
                .map(|line| line.get(indent..).unwrap_or("").trim_end()),
        );
    }
    trim_blank_lines(&out)
}

/// The Markdown of a Python docstring, the string literals `parts` as
/// written with their prefixes and quotes, one after another: their text,
/// as `inspect.cleandoc` has it, the first line stripped and the rest less
/// their common indent. `None` if one is a byte string, or a formatted or
/// template one: Python takes none of them for a docstring.
pub(crate) fn docstring_markdown(parts: &[&str]) -> Option<String> {
    let body: String = (parts.iter())
        .map(|part| string_value(part))
        .collect::<Option<_>>()?;
    let lines: Vec<String> = (body.lines())
        .map(|line| line.trim_end_matches('\r').replace('\t', "        "))
        .collect();
    let Some((first, rest)) = lines.split_first() else {
        return Some(String::new());
    };
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let indent = common_indent(&rest);
    let mut out = vec![first.trim()];
    out.extend(
        rest.iter()
            .map(|line| line.get(indent..).unwrap_or("").trim_end()),
    );
    Some(trim_blank_lines(&out))
}

/// The text of the Python string literal `string`: `None` for one that
/// isn't a constant `str`.
fn string_value(string: &str) -> Option<String> {
    let quote = string.find(['"', '\''])?;
    let (prefix, quoted) = string.split_at(quote);
    if prefix.contains(['b', 'B', 'f', 'F', 't', 'T']) {
        return None;
    }
    let delimiter = ["\"\"\"", "'''", "\"", "'"]
        .into_iter()
        .find(|delimiter| quoted.starts_with(delimiter) && quoted.len() >= 2 * delimiter.len())?;
    let body = &quoted[delimiter.len()..quoted.len() - delimiter.len()];
    Some(match prefix.contains(['r', 'R']) {
        true => body.to_owned(),
        false => unescape(body),
    })
}

/// `body`, a Python string's, with its escapes read. A `\N{…}`, or one
/// Python doesn't know, stays as written.
fn unescape(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let escape = &rest[at + 1..];
        let code = |from: usize, most: usize, radix: u32| {
            let digits = escape[from..]
                .chars()
                .take(most)
                .take_while(|c| c.is_digit(radix))
                .count();
            let value = u32::from_str_radix(&escape[from..from + digits], radix).ok();
            (value.and_then(char::from_u32), from + digits, digits)
        };
        let (read, taken) = match escape.chars().next() {
            Some('\n') => (None, 1),
            Some('\r') if escape.starts_with("\r\n") => (None, 2),
            Some(c @ ('\\' | '\'' | '"')) => (Some(c), 1),
            Some('a') => (Some('\x07'), 1),
            Some('b') => (Some('\x08'), 1),
            Some('f') => (Some('\x0c'), 1),
            Some('n') => (Some('\n'), 1),
            Some('r') => (Some('\r'), 1),
            Some('t') => (Some('\t'), 1),
            Some('v') => (Some('\x0b'), 1),
            Some('0'..='7') => match code(0, 3, 8) {
                (Some(c), end, _) => (Some(c), end),
                _ => (Some('\\'), 0),
            },
            Some(kind @ ('x' | 'u' | 'U')) => {
                let digits = match kind {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                match code(1, digits, 16) {
                    (Some(c), end, read) if read == digits => (Some(c), end),
                    _ => (Some('\\'), 0),
                }
            }
            _ => (Some('\\'), 0),
        };
        out.extend(read);
        rest = &escape[taken..];
    }
    out.push_str(rest);
    out
}

/// The fewest leading spaces of `lines` that aren't blank.
fn common_indent(lines: &[&str]) -> usize {
    (lines.iter())
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0)
}

/// `lines` joined, less blank lines at either end.
fn trim_blank_lines(lines: &[&str]) -> String {
    let blank = |line: &&str| line.trim().is_empty();
    let start = lines
        .iter()
        .position(|line| !blank(line))
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !blank(line))
        .map_or(start, |end| end + 1);
    lines[start..end].join("\n")
}

/// Whether `node` is a comment, and not a doc comment, in `language`.
fn plain_comment(language: &str, node: Node<'_>, text: &str) -> bool {
    let comment = text_of(node, text);
    match language {
        "rust" => {
            matches!(node.kind(), "line_comment" | "block_comment")
                && rust_doc(node.kind(), comment).is_none()
        }
        "python" => node.kind() == "comment",
        _ => node.kind() == "comment" && !is_block_doc(comment),
    }
}

/// The file's leading licence or header comment: the comments first in
/// the file, on rows one after another, if they're [`BOILERPLATE_ROWS`]
/// rows or more, or name a copyright, a licence or an SPDX identifier.
fn header(language: &str, root: Node<'_>, text: &str) -> Option<RangeInclusive<u32>> {
    let mut cursor = root.walk();
    let mut children = root.children(&mut cursor);
    let first = children.next()?;
    if !plain_comment(language, first, text) || !text[..first.start_byte()].trim().is_empty() {
        return None;
    }
    let mut rows = rows_of(first);
    let mut words = text_of(first, text).to_lowercase();
    for node in children {
        let next = rows_of(node);
        if !plain_comment(language, node, text) || *next.start() != rows.end() + 1 {
            // Code after a block comment's end, on its row: the row shows.
            if *next.start() <= *rows.end() && !plain_comment(language, node, text) {
                rows = *rows.start()..=rows.end().checked_sub(1)?;
            }
            break;
        }
        rows = *rows.start()..=*next.end();
        words.push_str(&text_of(node, text).to_lowercase());
    }
    if rows.end() < rows.start() {
        return None;
    }
    let named = ["copyright", "licence", "license", "spdx"]
        .iter()
        .any(|word| words.contains(word));
    let count = rows.end() - rows.start() + 1;
    (count >= BOILERPLATE_ROWS || (named && count > 1)).then_some(rows)
}

/// Whether `node`, a statement at the top of the file, imports in
/// `language`.
fn is_import(language: &str, node: Node<'_>, text: &str) -> bool {
    match (language, node.kind()) {
        ("rust", kind) => kind == "use_declaration",
        ("python", kind) => matches!(
            kind,
            "import_statement" | "import_from_statement" | "future_import_statement"
        ),
        (_, "import_statement") => true,
        // `require('m');`, for what loading it does.
        (_, "expression_statement") => {
            (node.named_child(0)).is_some_and(|call| is_require(call, text))
        }
        // `const x = require('m')`.
        (_, "lexical_declaration" | "variable_declaration") => {
            let mut cursor = node.walk();
            let declarators: Vec<_> = node.named_children(&mut cursor).collect();
            !declarators.is_empty()
                && declarators.into_iter().all(|declarator| {
                    (declarator.child_by_field_name("value"))
                        .is_some_and(|value| is_require(value, text))
                })
        }
        _ => false,
    }
}

/// Whether `node` is a call of `require`.
fn is_require(node: Node<'_>, text: &str) -> bool {
    node.kind() == "call_expression"
        && (node.child_by_field_name("function"))
            .is_some_and(|function| text_of(function, text) == "require")
}

/// The file's first run of imports, on rows one after another with
/// nothing between them, if it's [`BOILERPLATE_ROWS`] rows or more. A row
/// with code after an import, `use c; fn f() {}`, isn't the run's: it
/// stays shown.
fn imports(language: &str, root: Node<'_>, text: &str) -> Option<RangeInclusive<u32>> {
    let mut cursor = root.walk();
    let mut children = root.named_children(&mut cursor);
    let first = children.find(|node| is_import(language, *node, text))?;
    let mut run = rows_of(first);
    for node in children {
        let rows = rows_of(node);
        if is_import(language, node, text) && *rows.start() <= run.end() + 1 {
            run = *run.start()..=*rows.end();
        } else if rows.end() > run.end() || !plain_comment(language, node, text) {
            // Not a comment at the end of an import's row. Code that
            // starts on the run's last row ends the run a row before.
            if *rows.start() <= *run.end() && !plain_comment(language, node, text) {
                run = *run.start()..=rows.start().checked_sub(1)?;
            }
            break;
        }
    }
    (run.end() >= run.start() && run.end() - run.start() + 1 >= BOILERPLATE_ROWS).then_some(run)
}

// Each editor's reading mode.

/// The editors in reading mode, by entity, and the status bars followed.
#[derive(Default)]
struct Readings {
    editors: HashMap<EntityId, Reading>,
    /// Each workbench's status bar, followed to show `Reading`, with the
    /// text of the item it shows, if it does.
    bars: HashMap<EntityId, (Subscription, Option<SharedString>)>,
}

impl Global for Readings {}

/// An analysis of the buffer at this version in this language, and the
/// text's length then.
type Analysed = (Version, &'static str, Arc<(Analysis, usize)>);

/// One editor's reading mode.
struct Reading {
    /// Whether the editor was read-only before.
    was_read_only: bool,
    /// The buffer's version, selections and scroll as reading began.
    entered: Version,
    selections: SelectionState,
    /// Where the caret was then.
    caret: Range<usize>,
    scroll_top: f32,
    /// Where links resolve: the file and the workbench's root folder.
    doc_path: PathBuf,
    root: Option<PathBuf>,
    /// The bar the notes about typed keys go to.
    status_bar: WeakEntity<StatusBar>,
    /// The doc comments rendered, by index.
    docs: Vec<Doc>,
    /// The user's folds as reading began, by the starts of their first and
    /// last rows: closed again as it ends, even one opened while reading.
    own_folds: Vec<(Anchor, Anchor)>,
    /// The folds reading mode made, likewise.
    folds: Vec<(Anchor, Anchor)>,
    /// The first rows of those the user opened, which stay open.
    opened: Vec<Anchor>,
    /// The buffer's version the blocks and folds were built for.
    built: Option<Version>,
    /// The buffer's version the build waiting is for.
    scheduled: Option<Version>,
    /// Whether the build for it gave up waiting for the language or parse:
    /// it's made once the editor has them.
    unparsed: bool,
    /// Whether the text is too long for its language to parse whole, as of
    /// the last build: nothing renders or folds, and the status bar says so.
    too_long: bool,
    /// Whether the caret has moved since reading began: one that hasn't
    /// shows no comment's source.
    moved: bool,
    /// Where to keep the view's top as frames lay out and measure a large
    /// file's newly rendered comments, and for how many more of them at
    /// most.
    keep_top: Option<(Top, u32)>,
    /// The heading a link was followed to, until it's scrolled to.
    heading: Option<Goal>,
    /// The scroll as of the last frame, or as reading mode set it since:
    /// another is the user's or the host's.
    scroll_seen: f32,
    /// The scroll the last frame was laid out at: once it's another, that
    /// frame's blocks aren't where they'd be now.
    framed: f32,
    /// Whether vim said `E21` as of the last change.
    refused: bool,
    /// Whether the file is large, so renders only the doc comments in view.
    large: bool,
    /// The layout the doc comments rendered were last reconciled with, and
    /// how many builds in a row that has taken since they last agreed with
    /// those in view: a few at most, in case rendering them moves those in
    /// view back and forth.
    reconciled: (LayoutSeen, u32),
    /// The analysis last made.
    analysed: Option<Analysed>,
    /// The wait for edits to settle and the build after it.
    build: Task<()>,
    /// Whether the note that typed keys do nothing has shown.
    noted_keys: bool,
    _subscriptions: Vec<Subscription>,
}

/// A view's top: its buffer line, and how many rows of the block above
/// that line's row show before it.
#[derive(Clone, Copy)]
struct Top {
    line: f32,
    block: f32,
}

impl Top {
    /// The top of `view`, last laid out at scroll `framed`: scrolled since,
    /// it's taken to show none of a block.
    fn of(view: &EditorView, framed: f32) -> Option<Self> {
        let line = view.top_buffer_line()?;
        let block = (view.reserved_blocks().iter())
            .filter(|block| doc_index(block.id).is_some() && line.fract() == 0.)
            .filter(|_| view.scroll_top() == framed)
            .find_map(|block| {
                let host = view.blocks().iter().find(|host| host.id == block.id)?;
                let into = block.clip.top() - block.bounds.top();
                let left = block.bounds.bottom() - block.clip.top();
                (host.above == line as u32 && into > px(-0.5) && left > px(0.5))
                    .then(|| left / (block.bounds.size.height / host.rows as f32))
            })
            .unwrap_or(0.);
        Some(Self { line, block })
    }

    fn is(self, other: Self) -> bool {
        (self.line - other.line).abs() < 0.01 && (self.block - other.block).abs() < 0.01
    }

    /// Scrolls `view` back to it.
    fn scroll(self, view: &mut EditorView, cx: &mut Context<EditorView>) {
        view.scroll_to_buffer_line(self.line, cx);
        if self.block > 0. {
            view.set_scroll_top(view.scroll_top() - self.block, cx);
        }
    }
}

/// What of a frame changes which doc comments are in view: its top row, its
/// height in rows, how many folds the user has and its width.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct LayoutSeen {
    top: u32,
    shown: u32,
    folds: usize,
    width: u32,
}

/// A heading to scroll to: see [`go_to_heading`].
struct Goal {
    /// Where its doc comment starts.
    doc: Anchor,
    /// Its block among the comment's.
    block: usize,
    /// How many more frames to wait at most for the comments about it to be
    /// measured.
    frames: u32,
}

/// A doc comment rendered in a block.
struct Doc {
    /// Where its text starts and ends.
    start: Anchor,
    end: Anchor,
    /// [`DocComment::before`] and [`DocComment::after`].
    before: bool,
    after: bool,
    markdown: String,
    document: Arc<Document>,
    /// How many rows it rendered in when last measured.
    natural: Option<u32>,
    /// Whether `… more` was clicked, to show it whole.
    expanded: bool,
}

impl Doc {
    /// The rows it's drawn in: as many as it renders in, [`MAX_ROWS`] at
    /// most unless expanded; before it's measured, a row a line.
    fn rows(&self) -> u32 {
        let natural = (self.natural).unwrap_or_else(|| self.markdown.lines().count().max(1) as u32);
        match self.expanded {
            true => natural,
            false => natural.min(MAX_ROWS),
        }
    }

    fn overflows(&self) -> bool {
        !self.expanded && self.natural.is_some_and(|natural| natural > MAX_ROWS)
    }
}

/// How a doc comment is placed: its block's rows above its first row, and
/// what's drawn over of the source left showing below. A fold can't hide
/// its first row, nor a row alone.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fit {
    /// The comment's first row.
    row: u32,
    block: u32,
    /// The screen rows of its first row, if it's all there is on it: the
    /// rendered comment is drawn over them.
    covered: u32,
    /// The bytes of it that share a row with code: just they are covered.
    parts: Vec<Range<usize>>,
}

/// `view`'s carets, by byte and row, and its folds: what [`fit`] goes by.
struct Shown {
    carets: Vec<(usize, u32)>,
    folds: HashSet<(u32, u32)>,
}

impl Shown {
    /// `moved` is whether the caret has moved since reading began.
    fn of(model: &EditorModel, moved: bool) -> Shown {
        let text = model.text();
        Shown {
            carets: match moved {
                true => (model.selections().iter())
                    .map(|selection| {
                        let head = selection.head();
                        (head, text.offset_to_point(head).row)
                    })
                    .collect(),
                false => Vec::new(),
            },
            folds: (model.display().folds().iter())
                .map(|fold| (fold.start, fold.end))
                .collect(),
        }
    }
}

/// Where `doc` goes. What its fold leaves of its source is covered, unless
/// the user opened the fold, or a caret moved into it, to read it. Its block
/// is as tall then as with its first row covered.
fn fit(model: &EditorModel, doc: &Doc, shown: &Shown) -> Fit {
    let (snapshot, text) = (model.snapshot(), model.text());
    let (start, end) = (snapshot.resolve(&doc.start), snapshot.resolve(&doc.end));
    let (row, last) = (
        text.offset_to_point(start).row,
        text.offset_to_point(end).row,
    );
    let mut fit = Fit {
        row,
        block: doc.rows(),
        covered: 0,
        parts: Vec::new(),
    };
    let fold = doc_fold(row, last, doc.after);
    if fold > row && !shown.folds.contains(&(row, fold)) {
        return fit;
    }
    let whole = !doc.before && !(doc.after && last == row);
    let revealed = (shown.carets.iter())
        .any(|&(at, caret)| (start..end).contains(&at) || (whole && caret == row));
    let first = match whole {
        true => screen_rows(model, row),
        false => 0,
    };
    fit.block = fit.block.max(first + 1);
    if revealed {
        return fit;
    }
    fit.block -= first;
    fit.covered = first;
    if !whole {
        fit.parts.push(start..end.min(row_end(model, row)));
    }
    if doc.after && last > row {
        fit.parts.push(text.row_start(last)..end);
    }
    fit
}

/// Where the text of buffer row `row` ends, less its line ending.
fn row_end(model: &EditorModel, row: u32) -> usize {
    let text = model.text();
    let line = text.row_to_string(row);
    text.row_start(row) + line.trim_end_matches(['\r', '\n']).len()
}

/// How many screen rows buffer row `row` wraps to.
fn screen_rows(model: &EditorModel, row: u32) -> u32 {
    let display = model.display();
    let first = display.row_for_buffer_row(row);
    (first..display.row_count())
        .take_while(|&at| display.row(at).buffer_row == row)
        .count()
        .max(1) as u32
}

fn block_id(ix: usize) -> u64 {
    (BLOCK_TAG << 32) | ix as u64
}

/// The doc comment a block of reading mode's is for.
fn doc_index(id: u64) -> Option<usize> {
    (id >> 32 == BLOCK_TAG).then_some((id & u64::from(u32::MAX)) as usize)
}

fn readings(cx: &App) -> Option<&Readings> {
    cx.try_global::<Readings>()
}

/// Editor `id`'s reading mode, to change.
fn reading_mut(cx: &mut App, id: EntityId) -> Option<&mut Reading> {
    match cx.has_global::<Readings>() {
        true => cx.global_mut::<Readings>().editors.get_mut(&id),
        false => None,
    }
}

/// Whether `editor` is in reading mode.
pub(crate) fn is_reading(editor: &Entity<EditorView>, cx: &App) -> bool {
    readings(cx).is_some_and(|readings| readings.editors.contains_key(&editor.entity_id()))
}

/// Whether any editor is in reading mode.
#[cfg(test)]
pub(crate) fn any_reading(cx: &App) -> bool {
    readings(cx).is_some_and(|readings| !readings.editors.is_empty())
}

/// The Markdown of each doc comment `editor` renders, in order.
#[cfg(test)]
pub(crate) fn rendered(editor: &Entity<EditorView>, cx: &App) -> Vec<String> {
    (readings(cx).and_then(|readings| readings.editors.get(&editor.entity_id())))
        .map(|reading| {
            reading
                .docs
                .iter()
                .map(|doc| doc.markdown.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Why reading mode doesn't apply to an editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotHere {
    Markdown,
    Diff,
    Peek,
    Hex,
    Image,
    /// The viewer of a file too large to edit.
    LargeFile,
}

impl NotHere {
    fn message(self) -> SharedString {
        match self {
            NotHere::Markdown => tr!("workbench-status-reading-not-markdown"),
            NotHere::Diff => tr!("workbench-status-reading-not-diff"),
            NotHere::Peek => tr!("workbench-status-reading-not-peek"),
            NotHere::Hex => tr!("workbench-status-reading-not-hex"),
            NotHere::Image => tr!("workbench-status-reading-not-image"),
            NotHere::LargeFile => tr!("workbench-status-reading-not-large-file"),
        }
    }

    /// Why reading mode doesn't apply to the viewer `pane` shows, if it
    /// shows one: a hex or image viewer, or a file too large to edit.
    fn viewer(pane: &Pane) -> Option<NotHere> {
        let tab = pane.tabs().get(pane.active()?)?;
        if tab.hex_viewer().is_some() {
            Some(NotHere::Hex)
        } else if tab.image_viewer().is_some() {
            Some(NotHere::Image)
        } else if tab.viewer().is_some() {
            Some(NotHere::LargeFile)
        } else {
            None
        }
    }
}

impl Workbench {
    /// `editor.toggle_reading_mode`: reading mode on in the active editor,
    /// or off; where it doesn't apply, a toast says why. `in_peek` is
    /// whether the command was run from a peek's editor.
    pub(crate) fn toggle_reading_mode(
        &mut self,
        in_peek: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewer = NotHere::viewer(self.pane().read(cx));
        let editor = match (self.active_editor(cx).cloned(), viewer) {
            (Some(editor), None) => editor,
            (_, Some(viewer)) => {
                toast::show(cx, Toast::info(viewer.message()));
                return;
            }
            (None, None) => {
                log::info!("no editor to read");
                return;
            }
        };
        // A peek's editor resolves to the one it peeks from: that one
        // neither enters nor leaves.
        if !in_peek && is_reading(&editor, cx) {
            leave(&editor, Leave::Restore, cx);
            return;
        }
        let in_pane = self.pane().read(cx).active_editor() == Some(&editor);
        let not_here = if in_peek {
            Some(NotHere::Peek)
        } else if !in_pane {
            Some(NotHere::Diff)
        } else if is_markdown(editor.read(cx)) {
            Some(NotHere::Markdown)
        } else {
            None
        };
        if let Some(not_here) = not_here {
            toast::show(cx, Toast::info(not_here.message()));
            return;
        }
        let doc_path = (editor.read(cx).model().path().map(Path::to_owned))
            .unwrap_or_else(|| markdown_preview::doc_path(None, self.root()));
        let bar = self.status_bar().clone();
        enter(&editor, doc_path, self.root().map(Path::to_owned), &bar, cx);
        follow_bar(&bar, cx);
        window.refresh();
    }
}

/// Puts `editor` in reading mode.
fn enter(
    editor: &Entity<EditorView>,
    doc_path: PathBuf,
    root: Option<PathBuf>,
    bar: &Entity<StatusBar>,
    cx: &mut App,
) {
    let (was_read_only, entered, selections, scroll_top, refused, own_folds) = {
        let view = editor.read(cx);
        let model = view.model();
        let version = model.buffer().version();
        (
            view.is_read_only(),
            version,
            model.selection_state(),
            view.scroll_top(),
            refuses(view),
            anchor_folds(model, &folds_of(model)),
        )
    };
    editor.update(cx, |editor, cx| editor.set_read_only(true, cx));
    let id = editor.entity_id();
    let subscriptions = vec![
        cx.observe(editor, |editor, cx| editor_changed(&editor, cx)),
        cx.subscribe(editor, |editor, event: &EditorViewEvent, cx| {
            // Scrolled as a frame was laid out, to a caret, say.
            if matches!(event, EditorViewEvent::Scrolled { .. }) {
                scrolled(&editor, cx);
            }
        }),
        cx.observe_release(editor, move |_, cx| {
            if cx.has_global::<Readings>() {
                cx.global_mut::<Readings>().editors.remove(&id);
            }
        }),
    ];
    let reading = Reading {
        was_read_only,
        entered,
        selections,
        scroll_top,
        doc_path,
        root,
        status_bar: bar.downgrade(),
        docs: Vec::new(),
        own_folds,
        folds: Vec::new(),
        opened: Vec::new(),
        built: None,
        scheduled: None,
        unparsed: false,
        too_long: false,
        moved: false,
        keep_top: None,
        heading: None,
        scroll_seen: scroll_top,
        framed: scroll_top,
        refused,
        caret: editor.read(cx).model().primary_selection().range,
        large: false,
        reconciled: (LayoutSeen::default(), 0),
        analysed: None,
        build: Task::ready(()),
        noted_keys: false,
        _subscriptions: subscriptions,
    };
    cx.default_global::<Readings>().editors.insert(id, reading);
    build(editor, cx);
}

/// `copy` was split off `from`: if `from` reads, `copy`, which doesn't,
/// is read-only only if `from` was before it read.
pub(crate) fn split_off(from: &Entity<EditorView>, copy: &Entity<EditorView>, cx: &mut App) {
    let Some(reading) = readings(cx).and_then(|readings| readings.editors.get(&from.entity_id()))
    else {
        return;
    };
    let read_only = reading.was_read_only;
    copy.update(cx, |copy, cx| copy.set_read_only(read_only, cx));
}

/// How reading mode ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leave {
    /// The caret and scroll go back to where they were.
    Restore,
    /// The caret goes to the start of this row, shown.
    AtRow(u32),
}

/// Takes `editor` out of reading mode: see the module's docs.
pub(crate) fn leave(editor: &Entity<EditorView>, how: Leave, cx: &mut App) {
    if !is_reading(editor, cx) {
        return;
    }
    let Some(reading) = cx
        .global_mut::<Readings>()
        .editors
        .remove(&editor.entity_id())
    else {
        return;
    };
    let bar = reading.status_bar.clone();
    editor.update(cx, |view, cx| {
        let model = view.model_mut();
        let mine = resolve_folds(model, &reading.folds);
        let current = folds_of(model);
        // The user's: those made while reading, and those there before,
        // closed again if opened.
        let mut theirs: Vec<_> = current
            .iter()
            .filter(|fold| !mine.contains(fold))
            .cloned()
            .collect();
        for fold in resolve_folds(model, &reading.own_folds) {
            if fold.end() > fold.start() && !theirs.contains(&fold) {
                theirs.push(fold);
            }
        }
        theirs.sort_by_key(|fold| (*fold.start(), std::cmp::Reverse(*fold.end())));
        if theirs != current {
            // Carets stay where they are, in a fold or not.
            model.unfold_all();
            model.restore_folds(theirs);
        }
        let blocks: Vec<HostBlock> = (view.blocks().iter())
            .filter(|block| doc_index(block.id).is_none())
            .cloned()
            .collect();
        view.set_blocks(blocks, cx);
        view.set_read_only(reading.was_read_only, cx);
        let unchanged = view.model().buffer().version() == reading.entered;
        match how {
            Leave::Restore if unchanged => {
                view.model_mut()
                    .restore_selection_state(reading.selections.clone());
                view.set_scroll_top(reading.scroll_top, cx);
            }
            Leave::Restore => {}
            Leave::AtRow(row) => {
                let text = view.model().text();
                let start = text.row_start(row.min(text.row_count().saturating_sub(1)));
                view.select_and_reveal(start..start, cx);
            }
        }
        cx.notify();
    });
    if let Some(bar) = bar.upgrade() {
        sync_bar(&bar, cx);
    }
}

/// The editor's folds, as rows.
fn folds_of(model: &EditorModel) -> Vec<RangeInclusive<u32>> {
    (model.display().folds().iter())
        .map(|fold| fold.start..=fold.end)
        .collect()
}

/// `folds`, rows of `model`'s text, anchored at the starts of their first
/// and last rows.
fn anchor_folds(model: &EditorModel, folds: &[RangeInclusive<u32>]) -> Vec<(Anchor, Anchor)> {
    let (snapshot, text) = (model.snapshot(), model.text());
    let anchor = |row: u32| snapshot.anchor_before(text.row_start(row));
    (folds.iter())
        .map(|rows| (anchor(*rows.start()), anchor(*rows.end())))
        .collect()
}

/// The rows of `folds`, as anchored, in `model`'s text now.
fn resolve_folds(model: &EditorModel, folds: &[(Anchor, Anchor)]) -> Vec<RangeInclusive<u32>> {
    let (snapshot, text) = (model.snapshot(), model.text());
    let row = |anchor: &Anchor| text.offset_to_point(snapshot.resolve(anchor)).row;
    folds
        .iter()
        .map(|(start, end)| row(start)..=row(end))
        .collect()
}

/// Whether vim's message is that it refused an edit.
fn refuses(view: &EditorView) -> bool {
    (view.vim_state().and_then(|vim| vim.message()))
        .is_some_and(|message| message.starts_with(VIM_E21))
}

/// `editor` notified. An edit builds again once edits have been quiet for
/// [`DELAY`], and a build that gave up waiting for the parse is made once
/// it's there; a fold of reading mode's the user opened is noted, to stay
/// open; a caret moved on or off a comment's first row shows or covers it;
/// an edit vim refused says how to edit; a scroll not reading mode's ends
/// its own.
fn editor_changed(editor: &Entity<EditorView>, cx: &mut App) {
    let id = editor.entity_id();
    let view = editor.read(cx);
    let model = view.model();
    let version = model.buffer().version();
    let refused = refuses(view);
    let scroll = view.scroll_top();
    let parse_ready = parsed(view).is_ok();
    let caret = model.primary_selection().range;
    let current = folds_of(model);
    let Some(reading) = readings(cx).and_then(|readings| readings.editors.get(&id)) else {
        return;
    };
    let mine = resolve_folds(editor.read(cx).model(), &reading.folds);
    let Some(reading) = reading_mut(cx, id) else {
        return;
    };
    if scroll != reading.scroll_seen {
        reading.scroll_seen = scroll;
        reading.keep_top = None;
        reading.heading = None;
    }
    let newly_refused = refused && !reading.refused;
    reading.refused = refused;
    reading.moved |= version != reading.entered || caret != reading.caret;
    let built = reading.built == Some(version);
    let wait = !built && reading.scheduled != Some(version);
    let resume = !built && reading.unparsed && parse_ready;
    if built {
        for ix in (0..mine.len()).rev() {
            if !current.contains(&mine[ix]) {
                let (start, _) = reading.folds.remove(ix);
                reading.opened.push(start);
            }
        }
    }
    if newly_refused {
        note_keys(id, cx);
    }
    if wait {
        // Each edit waits again; other notifications don't.
        schedule(editor, DELAY, cx);
        if let Some(reading) = reading_mut(cx, id) {
            reading.scheduled = Some(version);
        }
    } else if resume {
        build(editor, cx);
    } else if built {
        refit(editor, Vec::new(), cx);
    }
}

/// The user or the host scrolled `editor`: reading mode no longer holds its
/// view, nor takes it to a heading.
fn scrolled(editor: &Entity<EditorView>, cx: &mut App) {
    let scroll = editor.read(cx).scroll_top();
    if let Some(reading) = reading_mut(cx, editor.entity_id()) {
        reading.scroll_seen = scroll;
        reading.keep_top = None;
        reading.heading = None;
    }
}

/// Scrolls `editor` with `scroll`, as reading mode's own.
fn scroll_own(
    editor: &Entity<EditorView>,
    cx: &mut App,
    scroll: impl FnOnce(&mut EditorView, &mut Context<EditorView>),
) {
    let top = editor.update(cx, |view, cx| {
        scroll(view, cx);
        view.scroll_top()
    });
    if let Some(reading) = reading_mut(cx, editor.entity_id()) {
        reading.scroll_seen = top;
    }
}

/// `editor`'s view in the frame just laid out: a large file's doc comments
/// in it are rendered, once it shows rows past those they were for, however
/// it was scrolled. `settled` is whether its blocks are the size they should
/// be, and `width` how wide it was laid out.
fn view_moved(editor: &Entity<EditorView>, settled: bool, width: Pixels, cx: &mut App) {
    let id = editor.entity_id();
    let framed = editor.read(cx).scroll_top();
    if let Some(reading) = reading_mut(cx, id) {
        reading.framed = framed;
    }
    let view = editor.read(cx);
    let version = view.model().buffer().version();
    let Some((top, shown)) = view.viewport_rows() else {
        return;
    };
    let folds = view.model().display().folds().len();
    // A large file's comments in view, as the frame laid them out, aren't
    // those rendered, more or fewer.
    let stale = (readings(cx).and_then(|readings| readings.editors.get(&id)))
        .filter(|reading| reading.large && reading.built == Some(version))
        .and_then(|reading| {
            let (at, _, analysis) = reading.analysed.as_ref()?;
            (*at == version).then(|| {
                let docs = &analysis.0.docs;
                let wanted: Vec<u32> = (docs_in_view(view, reading, docs).into_iter())
                    .map(|ix| *docs[ix].rows.start())
                    .collect();
                wanted != rendered_rows(view.model(), reading)
            })
        })
        .unwrap_or(false);
    let at = Top::of(view, framed);
    let scroll = view.scroll_top();
    let Some(mut reading) = reading_mut(cx, id) else {
        return;
    };
    // As the frame clamped it, if it did.
    reading.scroll_seen = scroll;
    // The comments newly rendered move the text, and again as they're
    // measured: back to where it was.
    if let Some((keep, frames)) = reading.keep_top.take() {
        let there = at.is_some_and(|at| at.is(keep));
        let again = frames > 1 && !(there && settled);
        if again {
            reading.keep_top = Some((keep, frames - 1));
        }
        scroll_own(editor, cx, |view, cx| {
            if !there {
                keep.scroll(view, cx);
            }
            // Over in the next frames, not at the user's next scroll; a
            // view put back is checked against the comments in the next.
            if again || !there {
                cx.notify();
            }
        });
        if again || !there {
            return;
        }
        // Settled where it was: the comments in view are checked now.
        let Some(settled) = reading_mut(cx, id) else {
            return;
        };
        reading = settled;
    }
    // Reading mode's own folds don't count: they change as it renders.
    let seen = LayoutSeen {
        top,
        shown,
        folds: folds.saturating_sub(reading.folds.len()),
        width: f32::from(width).to_bits(),
    };
    // Another layout, or comments that agree with it, end the run of builds.
    if reading.reconciled.0 != seen || (!stale && settled) {
        reading.reconciled = (seen, 0);
    }
    if stale && reading.reconciled.1 < RECONCILE_BUILDS {
        reading.reconciled.1 += 1;
        schedule(editor, Duration::ZERO, cx);
    } else if let Some(goal) = &mut reading.heading
        && !settled
    {
        // Waiting for the comments about it to be measured.
        goal.frames = goal.frames.saturating_sub(1);
        if goal.frames == 0 {
            reading.heading = None;
        } else {
            editor.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Builds `editor`'s blocks and folds again after `delay`, in place of any
/// build waiting.
fn schedule(editor: &Entity<EditorView>, delay: Duration, cx: &mut App) {
    let weak = editor.downgrade();
    let task = cx.spawn(async move |cx| {
        if !delay.is_zero() {
            cx.background_executor().timer(delay).await;
        }
        cx.update(|cx| {
            if let Some(editor) = weak.upgrade() {
                build(&editor, cx);
            }
        });
    });
    if let Some(reading) = reading_mut(cx, editor.entity_id()) {
        reading.build = task;
    }
}

/// Of `docs`, sorted, the indices of those in `editor`'s view as its last
/// frame laid it out: with a row of theirs laid out, or rendered by
/// `reading` with their block in view. A fold's hidden rows aren't laid
/// out, so a comment inside one the user made isn't in view. Before the
/// first frame, or with one that shows none of the view's rows (scrolled
/// since), those on the rows a view's height from its top that no fold
/// hides. A frame filled by one comment's block has no rows: just that one is
/// in view.
fn docs_in_view(editor: &EditorView, reading: &Reading, docs: &[DocComment]) -> Vec<usize> {
    let view = editor.viewport_rows().unwrap_or((0, 50));
    let rows = rows_about(editor, view, 0, 1);
    let model = editor.model();
    let display = model.display();
    let laid_out = |row: u32| editor.shows_buffer_row(row) == Some(true);
    let current = rows.clone().any(laid_out);
    let in_view = |row: u32| match current {
        true => laid_out(row),
        false => display.row(display.row_for_buffer_row(row)).buffer_row == row,
    };
    // The first rows of the comments rendered whose blocks are in view.
    let (snapshot, text) = (model.snapshot(), model.text());
    let blocks: HashSet<u32> = (editor.reserved_blocks().iter())
        .filter(|block| block.bounds.intersects(&block.clip))
        .filter_map(|block| reading.docs.get(doc_index(block.id)?))
        .map(|doc| text.offset_to_point(snapshot.resolve(&doc.start)).row)
        .collect();
    if !current && editor.scroll_top() == reading.framed && filled_by_block(editor, view.0) {
        return (0..docs.len())
            .filter(|ix| blocks.contains(docs[*ix].rows.start()))
            .collect();
    }
    let first = docs.partition_point(|doc| *doc.rows.end() < rows.start);
    (first..docs.len())
        .take_while(|ix| *docs[*ix].rows.start() < rows.end)
        .filter(|ix| {
            let doc = &docs[*ix];
            let on = *doc.rows.start().max(&rows.start)..=*doc.rows.end().min(&(rows.end - 1));
            on.into_iter().any(in_view) || (current && blocks.contains(doc.rows.start()))
        })
        .collect()
}

/// Whether the last frame was all one doc comment's block, the one above
/// buffer row `top`, still first in view: a vim scroll since starts at
/// another row. A host's scroll since is the caller's to check.
fn filled_by_block(editor: &EditorView, top: u32) -> bool {
    (editor.reserved_blocks().iter())
        .filter(|block| doc_index(block.id).is_some())
        .filter(|block| {
            block.bounds.top() <= block.clip.top() && block.bounds.bottom() >= block.clip.bottom()
        })
        .any(|block| (editor.blocks().iter()).any(|host| host.id == block.id && host.above == top))
}

/// The first rows of the doc comments `reading` renders.
fn rendered_rows(model: &EditorModel, reading: &Reading) -> Vec<u32> {
    let (snapshot, text) = (model.snapshot(), model.text());
    (reading.docs.iter())
        .map(|doc| text.offset_to_point(snapshot.resolve(&doc.start)).row)
        .collect()
}

/// The buffer rows from `above` times the height of the view, which shows
/// `shown` rows from buffer row `top`, before its top to `below` after it.
fn rows_about(editor: &EditorView, (top, shown): (u32, u32), above: u32, below: u32) -> Range<u32> {
    let display = editor.model().display();
    let first = display.row_for_buffer_row(top);
    let count = display.row_count().max(1);
    let row = |display_row: u32| display.row(display_row.min(count - 1)).buffer_row;
    let start = row(first.saturating_sub(above * shown));
    let end = row(first.saturating_add(below * shown)) + 1;
    start..end
}

/// What reading mode can read of an editor's text: [`parsed`].
enum Parsed<'a> {
    /// Its language, one in [`LANGUAGES`], and its tree for the text as it
    /// is now.
    Tree(&'static str, &'a Tree),
    /// No language, or one reading mode doesn't read: nothing to do.
    Unread,
    /// Too long for its language to parse whole, so it has no tree: nothing
    /// renders or folds, and the status bar says why (follow-up T921).
    TooLong,
}

/// What reading mode can read of the editor's text as it is now: `Err`
/// while the language loads or the parse catches up.
fn parsed(editor: &EditorView) -> Result<Parsed<'_>, ()> {
    let Some(syntax) = editor.syntax() else {
        return match editor.is_loading_language() {
            true => Err(()),
            false => Ok(Parsed::Unread),
        };
    };
    let language = syntax.language();
    let name = language.name();
    if !LANGUAGES.contains(&name) || syntax.failed() {
        return Ok(Parsed::Unread);
    }
    if editor.model().text().len() > language.parse_limit() {
        return Ok(Parsed::TooLong);
    }
    let current = syntax.version() == editor.model().buffer().version();
    match (current && !syntax.needs_parse(), syntax.tree()) {
        (true, Some(tree)) => Ok(Parsed::Tree(name, tree)),
        (true, None) => Ok(Parsed::Unread),
        (false, _) => Err(()),
    }
}

/// Builds `editor`'s blocks and folds for its text as it is now, or waits
/// for its language and parse: see the module's docs.
fn build(editor: &Entity<EditorView>, cx: &mut App) {
    build_try(editor, 0, cx);
}

fn build_try(editor: &Entity<EditorView>, tries: u32, cx: &mut App) {
    let id = editor.entity_id();
    if !readings(cx).is_some_and(|readings| readings.editors.contains_key(&id)) {
        return;
    }
    let view = editor.read(cx);
    let version = view.model().buffer().version();
    let cached = (readings(cx).and_then(|readings| readings.editors.get(&id)))
        .and_then(|reading| reading.analysed.clone());
    let parsed = parsed(view);
    let too_long = matches!(parsed, Ok(Parsed::TooLong));
    let analysis = match parsed {
        // A large file builds again as its view moves: the text as it was.
        Ok(Parsed::Tree(language, _))
            if cached
                .as_ref()
                .is_some_and(|(at, name, _)| *at == version && *name == language) =>
        {
            cached.map(|(_, _, analysis)| analysis)
        }
        Ok(Parsed::Tree(language, tree)) => {
            let text = view.model().text().to_string();
            let analysis = Arc::new((analyse(language, tree, &text), text.len()));
            if let Some(reading) = reading_mut(cx, id) {
                reading.analysed = Some((version, language, analysis.clone()));
            }
            Some(analysis)
        }
        Ok(Parsed::Unread | Parsed::TooLong) => None,
        Err(()) => {
            if tries < PARSE_TRIES {
                let weak = editor.downgrade();
                let task = cx.spawn(async move |cx| {
                    cx.background_executor().timer(DELAY).await;
                    cx.update(|cx| {
                        if let Some(editor) = weak.upgrade() {
                            build_try(&editor, tries + 1, cx);
                        }
                    });
                });
                if let Some(reading) = reading_mut(cx, id) {
                    reading.build = task;
                    reading.scheduled = Some(version);
                    reading.unparsed = false;
                }
            } else if let Some(reading) = reading_mut(cx, id) {
                reading.scheduled = Some(version);
                reading.unparsed = true;
            }
            return;
        }
    };
    if let Some(reading) = reading_mut(cx, id).filter(|reading| reading.too_long != too_long) {
        reading.too_long = too_long;
        if let Some(bar) = reading.status_bar.upgrade() {
            sync_bar(&bar, cx);
        }
    }
    let analysis = analysis.unwrap_or_default();
    let (all, bytes) = &*analysis;
    let large = *bytes >= LARGE_BYTES || all.docs.len() > LARGE_DOCS;
    let view = editor.read(cx);
    let reading = readings(cx).and_then(|readings| readings.editors.get(&id));
    let analysis = match (large, reading) {
        (true, Some(reading)) => Analysis {
            docs: (docs_in_view(view, reading, &all.docs).into_iter())
                .map(|ix| all.docs[ix].clone())
                .collect(),
            header: all.header.clone(),
            imports: all.imports.clone(),
        },
        _ => all.clone(),
    };
    apply(editor, analysis, version, large, cx);
}

/// Folds and renders `analysis` in `editor`, built for its buffer at
/// `version`, in place of what reading mode had there.
fn apply(
    editor: &Entity<EditorView>,
    analysis: Analysis,
    version: Version,
    large: bool,
    cx: &mut App,
) {
    let id = editor.entity_id();
    let Some(mut reading) = cx.global_mut::<Readings>().editors.remove(&id) else {
        return;
    };
    let wanted = analysis.folds();
    let same_text = reading.built == Some(version);
    reading.keep_top = None;
    if large && same_text {
        // Only the rows rendered change: the view stays on its text.
        reading.keep_top = Top::of(editor.read(cx), reading.framed).map(|top| (top, KEEP_FRAMES));
        // The scroll as it is, the host's: the next frame's clamp of it
        // isn't taken for the user's scroll.
        editor.update(cx, |view, cx| view.set_scroll_top(view.scroll_top(), cx));
    } else {
        reading.heading = None;
    }
    let mut kept: HashMap<String, (Option<u32>, bool)> = (reading.docs.drain(..))
        .map(|doc| (doc.markdown, (doc.natural, doc.expanded)))
        .collect();
    editor.update(cx, |view, cx| {
        let model = view.model_mut();
        let opened: HashSet<u32> = {
            let (snapshot, text) = (model.snapshot(), model.text());
            (reading.opened.iter())
                .map(|anchor| text.offset_to_point(snapshot.resolve(anchor)).row)
                .collect()
        };
        let current = folds_of(model);
        let mine = resolve_folds(model, &reading.folds);
        let others: Vec<_> = current
            .iter()
            .filter(|fold| !mine.contains(fold))
            .cloned()
            .collect();
        // Not over the user's own, nor one of theirs they opened.
        let own = resolve_folds(model, &reading.own_folds);
        let made: Vec<_> = (wanted.into_iter())
            .filter(|rows| {
                !opened.contains(rows.start()) && !others.contains(rows) && !own.contains(rows)
            })
            .collect();
        let present: Vec<_> = mine
            .iter()
            .filter(|fold| current.contains(fold))
            .cloned()
            .collect();
        if present != made {
            model.unfold_all();
            model.restore_folds(others);
            model.fold_all_exact(made.clone());
        }
        // Those the editor made: one it couldn't isn't taken for one the
        // user opened.
        let folded = folds_of(model);
        let made: Vec<_> = (made.into_iter())
            .filter(|rows| folded.contains(rows))
            .collect();
        reading.folds = anchor_folds(model, &made);
        let snapshot = model.snapshot().clone();
        reading.docs = (analysis.docs.into_iter())
            .map(|doc| {
                let (natural, expanded) = kept.remove(&doc.markdown).unwrap_or((None, false));
                Doc {
                    start: snapshot.anchor_before(doc.bytes.start),
                    end: snapshot.anchor_before(doc.bytes.end),
                    before: doc.before,
                    after: doc.after,
                    document: Arc::new(fe_markdown::parse(&doc.markdown)),
                    markdown: doc.markdown,
                    natural,
                    expanded,
                }
            })
            .collect();
        set_blocks(view, &reading, cx);
        cx.notify();
    });
    reading.built = Some(version);
    reading.scheduled = None;
    reading.unparsed = false;
    reading.large = large;
    cx.global_mut::<Readings>().editors.insert(id, reading);
}

/// Puts a block above each of `reading`'s doc comments in `view`, in place
/// of reading mode's others, leaving the host's other blocks be.
fn set_blocks(view: &mut EditorView, reading: &Reading, cx: &mut Context<EditorView>) {
    let model = view.model();
    let shown = Shown::of(model, reading.moved);
    let mine = reading.docs.iter().enumerate().map(|(ix, doc)| {
        let fit = fit(model, doc, &shown);
        HostBlock {
            above: fit.row,
            rows: fit.block,
            kind: HostBlockKind::Reserve,
            id: block_id(ix),
        }
    });
    let blocks: Vec<HostBlock> = (view.blocks().iter())
        .filter(|block| doc_index(block.id).is_none())
        .cloned()
        .chain(mine)
        .collect();
    view.set_blocks(blocks, cx);
}

/// Places `editor`'s doc comments again, after `changes`: the rows a
/// comment was measured to render in, or that its `… more` was clicked.
fn refit(editor: &Entity<EditorView>, changes: Vec<Change>, cx: &mut App) {
    let id = editor.entity_id();
    if !is_reading(editor, cx) {
        return;
    }
    let Some(mut reading) = cx.global_mut::<Readings>().editors.remove(&id) else {
        return;
    };
    for (ix, natural, expand) in changes {
        if let Some(doc) = reading.docs.get_mut(ix) {
            doc.natural = natural.or(doc.natural);
            doc.expanded |= expand;
        }
    }
    editor.update(cx, |view, cx| set_blocks(view, &reading, cx));
    cx.global_mut::<Readings>().editors.insert(id, reading);
}

// The status bar.

/// Follows `bar` to show `Reading` while its active item reads.
fn follow_bar(bar: &Entity<StatusBar>, cx: &mut App) {
    let id = bar.entity_id();
    if !(cx.default_global::<Readings>().bars).contains_key(&id) {
        let subscription = cx.observe(bar, |bar, cx| sync_bar(&bar, cx));
        (cx.global_mut::<Readings>().bars).insert(id, (subscription, None));
    }
    sync_bar(bar, cx);
}

/// Shows `Reading` on `bar` if its active item is an editor reading, or
/// takes it off: with why nothing renders if its text is too long to parse.
fn sync_bar(bar: &Entity<StatusBar>, cx: &mut App) {
    let Some(readings) = readings(cx) else { return };
    let item = bar.read(cx).item_id();
    let reading = item.and_then(|item| readings.editors.get(&item.0));
    let text = reading.map(|reading| match reading.too_long {
        true => tr!("workbench-status-reading-too-long"),
        false => tr!("workbench-status-reading"),
    });
    let Some((_, shown)) = readings.bars.get(&bar.entity_id()) else {
        return;
    };
    if *shown == text {
        return;
    }
    if let Some((_, shown)) = cx.global_mut::<Readings>().bars.get_mut(&bar.entity_id()) {
        *shown = text.clone();
    }
    bar.update(cx, |bar, cx| match text {
        Some(text) => bar.set_item(
            StatusItem {
                id: READING_ITEM.into(),
                side: StatusSide::Left,
                priority: 15,
                text,
                command: fe_command::Invocation::of(TOGGLE).ok(),
            },
            cx,
        ),
        None => bar.remove_item(READING_ITEM, cx),
    });
}

/// Whether `keystroke` types into the text, or would edit it as a key:
/// Enter, Tab, Backspace or Delete.
fn types(keystroke: &gpui::Keystroke) -> bool {
    let held = keystroke.modifiers;
    if held.control || held.platform || held.function {
        return false;
    }
    let typed = (keystroke.key_char.as_deref()).is_some_and(|text| !text.is_empty());
    typed
        || matches!(
            keystroke.key.as_str(),
            "enter" | "tab" | "backspace" | "delete"
        )
}

/// A key went down in `editor`'s pane: the first that would type into it
/// while it reads, with vim off and the editor focused, says on the status
/// bar how to edit. Vim's keys are motions too, so with it on the first
/// edit it refuses does: [`editor_changed`].
fn key_down(editor: &Entity<EditorView>, event: &KeyDownEvent, window: &Window, cx: &mut App) {
    let id = editor.entity_id();
    if !is_reading(editor, cx) {
        return;
    }
    let view = editor.read(cx);
    if view.vim_state().is_some()
        || !gpui::Focusable::focus_handle(view, cx).is_focused(window)
        || !types(&event.keystroke)
    {
        return;
    }
    note_keys(id, cx);
}

/// Says once on the status bar, while editor `id` reads, how to edit.
fn note_keys(id: EntityId, cx: &mut App) {
    let Some(reading) = reading_mut(cx, id).filter(|reading| !reading.noted_keys) else {
        return;
    };
    reading.noted_keys = true;
    let bar = reading.status_bar.clone();
    let text = match pane_toolbar::shortcut(TOGGLE, cx) {
        Some(key) => tr!("workbench-status-reading-keys", key = key),
        None => tr!("workbench-status-reading-keys-unbound"),
    };
    let item = StatusItem {
        id: KEYS_ITEM.into(),
        side: StatusSide::Left,
        priority: 16,
        text,
        command: None,
    };
    if let Some(bar) = bar.upgrade() {
        bar.update(cx, |bar, cx| bar.show_expiring(item.into(), KEYS_SHOWN, cx));
    }
}

/// The pane's listener for keys down in its active editor while that
/// reads: see [`key_down`].
pub(crate) fn key_listener(
    pane: &Pane,
    cx: &App,
) -> Option<impl Fn(&KeyDownEvent, &mut Window, &mut App) + use<>> {
    let editor = pane.active_editor()?.clone();
    if !is_reading(&editor, cx) {
        return None;
    }
    Some(
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            key_down(&editor, event, window, cx)
        },
    )
}

// Drawing.

/// A click on doc comment `ix`'s block: the caret to its first row, or,
/// double or with the platform key, out of reading mode there.
fn clicked(editor: &Entity<EditorView>, ix: usize, event: &MouseDownEvent, cx: &mut App) {
    let Some(start) = (readings(cx).and_then(|readings| readings.editors.get(&editor.entity_id())))
        .and_then(|reading| reading.docs.get(ix))
        .map(|doc| doc.start)
    else {
        return;
    };
    let row = {
        let model = editor.read(cx).model();
        model
            .text()
            .offset_to_point(model.snapshot().resolve(&start))
            .row
    };
    if event.click_count >= 2 || event.modifiers.secondary() {
        leave(editor, Leave::AtRow(row), cx);
        return;
    }
    // Even where the caret already was, its source shows.
    if let Some(reading) = reading_mut(cx, editor.entity_id()) {
        reading.moved = true;
    }
    editor.update(cx, |view, cx| {
        let start = view.model().snapshot().resolve(&start);
        view.model_mut().set_cursor(start);
        cx.notify();
    });
}

/// A link in a rendered comment: a file opens in `pane`, at the `#L12`
/// line it names; a web or mail link in the browser; an anchor goes to the
/// heading of `editor`'s comments it names, as the Markdown preview's do.
fn link_handler(
    editor: WeakEntity<EditorView>,
    ix: usize,
    pane: WeakEntity<Pane>,
    doc_path: PathBuf,
    root: Option<PathBuf>,
) -> LinkHandler {
    Rc::new(move |dest: &str, window: &mut Window, cx: &mut App| {
        match fe_markdown::link_target(dest, &doc_path, root.as_deref()) {
            LinkTarget::Web(url) => cx.open_url(&url),
            LinkTarget::File { path, line } => {
                let reveal = markdown_preview::line_reveal(line);
                let pane = pane.clone();
                window.defer(cx, move |window, cx| {
                    pane.update(cx, |pane, cx| pane.open_at(path, reveal, window, cx))
                        .ok();
                });
            }
            LinkTarget::Anchor(slug) => {
                if let Some(editor) = editor.upgrade() {
                    go_to_heading(&editor, ix, &slug, cx);
                }
            }
            LinkTarget::Unsupported => log::info!("reading mode doesn't follow {dest}"),
        }
    })
}

/// Follows a `#slug` link in doc comment `from` of `editor`: to the heading
/// it names there, or else the first in another comment, shown whole. In a
/// large file that may be one not rendered: the view goes to its row, which
/// renders it. A frame scrolls on to the heading: [`scroll_to_heading`].
fn go_to_heading(editor: &Entity<EditorView>, from: usize, slug: &str, cx: &mut App) {
    let id = editor.entity_id();
    let Some(reading) = readings(cx).and_then(|readings| readings.editors.get(&id)) else {
        return;
    };
    let block_in = |document: &Document| {
        let heading = document.heading(slug)?.lines.start;
        (document.blocks.iter()).position(|block| block.lines.contains(&heading))
    };
    let in_doc = |ix: usize| {
        let doc = reading.docs.get(ix)?;
        Some((doc.start, block_in(&doc.document)?))
    };
    let view = editor.read(cx);
    let model = view.model();
    let version = model.buffer().version();
    let anywhere = || match reading.large {
        false => (0..reading.docs.len()).find_map(in_doc),
        // Those analysed at the text's version.
        true => {
            let (at, _, analysis) = reading.analysed.as_ref()?;
            let docs = (*at == version).then_some(&analysis.0.docs)?;
            docs.iter().find_map(|doc| {
                let block = block_in(&fe_markdown::parse(&doc.markdown))?;
                Some((model.snapshot().anchor_before(doc.bytes.start), block))
            })
        }
    };
    let Some((doc, block)) = in_doc(from).or_else(anywhere) else {
        log::info!("reading mode shows no heading #{slug}");
        return;
    };
    let row = (model.text())
        .offset_to_point(model.snapshot().resolve(&doc))
        .row;
    let rendered = doc_at(model, reading, &doc);
    let goal = Goal {
        doc,
        block,
        frames: KEEP_FRAMES,
    };
    if let Some(reading) = reading_mut(cx, id) {
        reading.keep_top = None;
        reading.heading = Some(goal);
    }
    match rendered {
        Some(ix) => {
            refit(editor, vec![(ix, None, true)], cx);
            editor.update(cx, |_, cx| cx.notify());
        }
        None => scroll_own(editor, cx, |view, cx| {
            view.scroll_to_buffer_line(row as f32, cx)
        }),
    }
}

/// The doc comment rendered of `reading` that starts at `start`.
fn doc_at(model: &EditorModel, reading: &Reading, start: &Anchor) -> Option<usize> {
    let snapshot = model.snapshot();
    let at = snapshot.resolve(start);
    (reading.docs.iter()).position(|doc| snapshot.resolve(&doc.start) == at)
}

/// Scrolls `editor` to the heading a link was followed to, from where the
/// frame being drawn laid its comment's block: once that's rendered, and
/// the view isn't held elsewhere.
fn scroll_to_heading(
    editor: &Entity<EditorView>,
    style: &MarkdownStyle,
    line_height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let id = editor.entity_id();
    let Some(reading) = readings(cx).and_then(|readings| readings.editors.get(&id)) else {
        return;
    };
    let model = editor.read(cx).model();
    let Some(goal) = &reading.heading else {
        return;
    };
    let Some(ix) = doc_at(model, reading, &goal.doc).filter(|_| reading.keep_top.is_none()) else {
        return;
    };
    let (doc, at) = (&reading.docs[ix], goal.block);
    let start = model.snapshot().resolve(&doc.start);
    let row = model.text().offset_to_point(start).row;
    // What's above the heading, laid out alone, is as tall as in place.
    let above = Document {
        blocks: doc.document.blocks.iter().take(at).cloned().collect(),
    };
    let block = (editor.read(cx).reserved_blocks().iter())
        .find(|block| doc_index(block.id) == Some(ix))
        .copied();
    if let Some(reading) = reading_mut(cx, id) {
        reading.heading = None;
    }
    let Some(block) = block else {
        return;
    };
    let (_, width) = across(editor, row, &block, cx);
    let offset = match above.blocks.is_empty() {
        true => px(0.),
        false => {
            let mut element = document_element(&Arc::new(above), style, ElementOptions::default());
            let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            element.layout_as_root(space, window, cx).height
        }
    };
    let below = block.bounds.top() + offset - block.clip.top();
    let editor = editor.clone();
    window.defer(cx, move |_, cx| {
        refit(&editor, vec![(ix, None, true)], cx);
        scroll_own(&editor, cx, |view, cx| {
            let top = view.scroll_top() + f32::from(below) / line_height;
            view.set_scroll_top(top, cx);
        });
    });
}

/// Where a comment's block is drawn across `editor`: the left of its text
/// on `row`, and how wide.
fn across(
    editor: &Entity<EditorView>,
    row: u32,
    block: &fe_gpui::ReservedBlock,
    cx: &mut App,
) -> (Pixels, Pixels) {
    let left = (editor.update(cx, |view, _| text_left(view, row)))
        .unwrap_or(block.clip.left())
        .max(block.clip.left());
    (left, (block.clip.right() - left - INSET).max(px(120.)))
}

/// A doc comment's block as drawn: its rendered comment, and its
/// `… more` if it's cut short.
fn block_element(
    editor: &Entity<EditorView>,
    ix: usize,
    document: &Arc<Document>,
    style: &MarkdownStyle,
    link: &LinkHandler,
    width: Pixels,
) -> AnyElement {
    let options = ElementOptions {
        on_link: Some(link.clone()),
        ..ElementOptions::default()
    };
    let editor = editor.clone();
    div()
        .id(("reading-doc", ix))
        .debug_selector(|| format!("{}{ix}", verbatim!("reading-doc-")))
        .w(width)
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            clicked(&editor, ix, event, cx);
            cx.stop_propagation();
        })
        .child(document_element(document, style, options))
        .into_any_element()
}

/// What covers the source left showing under a comment, behind it: a click
/// on it is one on the comment.
fn cover_element(
    editor: &Entity<EditorView>,
    ix: usize,
    name: &'static str,
    style: &MarkdownStyle,
    cover: gpui::Size<Pixels>,
) -> AnyElement {
    let editor = editor.clone();
    div()
        .id((name, ix))
        .debug_selector(|| format!("{name}-{ix}"))
        .w(cover.width)
        .h(cover.height)
        .bg(style.background)
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            clicked(&editor, ix, event, cx);
            cx.stop_propagation();
        })
        .into_any_element()
}

fn more_element(editor: &Entity<EditorView>, ix: usize, style: &MarkdownStyle) -> AnyElement {
    let editor = editor.clone();
    div()
        .id(("reading-more", ix))
        .debug_selector(|| format!("{}{ix}", verbatim!("reading-more-")))
        .px(INSET)
        .bg(style.background)
        .text_color(style.link)
        .cursor_pointer()
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            let editor = editor.clone();
            window.defer(cx, move |_, cx| refit(&editor, vec![(ix, None, true)], cx));
            cx.stop_propagation();
        })
        .child(tr!("workbench-status-reading-more"))
        .into_any_element()
}

/// Where the text of `row` starts in the last frame, past its indent, or
/// the text's left edge: `None` if neither was laid out.
fn text_left(view: &mut EditorView, row: u32) -> Option<Pixels> {
    let (at, top) = {
        let text = view.model().text();
        let row = row.min(text.row_count().saturating_sub(1));
        let line = text.row_to_string(row);
        let top = view.viewport_rows().map(|(top, _)| text.row_start(top));
        (
            text.row_start(row) + (line.len() - line.trim_start().len()),
            top,
        )
    };
    (view.caret_bounds_at(at))
        .or_else(|| view.caret_bounds_at(top?))
        .map(|bounds| bounds.left())
}

/// What links in an editor's comments resolve against, and open in.
struct Links {
    pane: WeakEntity<Pane>,
    doc_path: PathBuf,
    root: Option<PathBuf>,
}

/// The rendered doc comments laid out over their blocks, and over the rows
/// of source left below those, with what to clip each to.
fn prepaint(
    editor: &Entity<EditorView>,
    links: &Links,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(AnyElement, Bounds<Pixels>)> {
    let (drawn, changes) = lay_out(editor, links, window, cx);
    let editor = editor.clone();
    window.defer(cx, move |_, cx| {
        let settled = changes.is_empty();
        if !settled {
            refit(&editor, changes, cx);
        }
        view_moved(&editor, settled, width, cx);
    });
    drawn
}

/// A comment's measure, or its `… more` clicked: see [`refit`].
type Change = (usize, Option<u32>, bool);

/// [`prepaint`]'s comments laid out, and which need their blocks refitted.
fn lay_out(
    editor: &Entity<EditorView>,
    links: &Links,
    window: &mut Window,
    cx: &mut App,
) -> (Vec<(AnyElement, Bounds<Pixels>)>, Vec<Change>) {
    let mut drawn = Vec::new();
    let mut changes = Vec::new();
    let blocks: Vec<_> = (editor.read(cx).reserved_blocks().iter())
        .filter(|block| doc_index(block.id).is_some())
        .copied()
        .collect();
    if blocks.is_empty() {
        return (drawn, changes);
    }
    let style = markdown_preview::style(editor.read(cx).theme(), cx);
    let theme = editor.read(cx).theme();
    let line_height = f32::from((theme.font_size * theme.line_height).round()).max(1.);
    let Some(reading) = readings(cx).and_then(|readings| readings.editors.get(&editor.entity_id()))
    else {
        return (drawn, changes);
    };
    let shown = Shown::of(editor.read(cx).model(), reading.moved);
    for block in blocks {
        let Some(ix) = doc_index(block.id) else {
            continue;
        };
        let Some(doc) = (readings(cx))
            .and_then(|readings| readings.editors.get(&editor.entity_id()))
            .and_then(|reading| reading.docs.get(ix))
        else {
            continue;
        };
        let fit = fit(editor.read(cx).model(), doc, &shown);
        let (document, more, measured) = (doc.document.clone(), doc.overflows(), doc.natural);
        // Wrapped otherwise than when its block was set, say.
        let rows = (f32::from(block.bounds.size.height) / line_height).round() as u32;
        if rows != fit.block {
            changes.push((ix, None, false));
        }
        for part in &fit.parts {
            let right = block.clip.right();
            let boxes = editor.update(cx, |view, _| part_bounds(view, part, line_height, right));
            for at in boxes {
                let cover = cover_element(editor, ix, verbatim!("reading-part"), &style, at.size);
                draw_at(cover, at.origin, block.clip, &mut drawn, window, cx);
            }
        }
        let mut area = block.bounds;
        area.size.height += px(line_height * fit.covered as f32);
        let mask = area.intersect(&block.clip);
        if mask.size.height <= px(0.) || mask.size.width <= px(0.) {
            continue;
        }
        let (left, width) = across(editor, fit.row, &block, cx);
        let link = link_handler(
            editor.downgrade(),
            ix,
            links.pane.clone(),
            links.doc_path.clone(),
            links.root.clone(),
        );
        if fit.covered > 0 {
            let top = block.bounds.bottom();
            let cover = size((block.clip.right() - left).max(px(0.)), area.bottom() - top);
            let cover = cover_element(editor, ix, verbatim!("reading-cover"), &style, cover);
            draw_at(cover, point(left, top), mask, &mut drawn, window, cx);
        }
        let mut element = block_element(editor, ix, &document, &style, &link, width);
        let laid = element.layout_as_root(
            size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
            window,
            cx,
        );
        let natural = (f32::from(laid.height) / line_height).ceil().max(1.) as u32;
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            element.prepaint_at(point(left, area.top()), window, cx);
        });
        drawn.push((element, mask));
        if more {
            let mut more = more_element(editor, ix, &style);
            let laid = more.layout_as_root(
                size(AvailableSpace::MinContent, AvailableSpace::MinContent),
                window,
                cx,
            );
            let at = point(
                block.clip.right() - laid.width - INSET,
                area.bottom() - laid.height,
            );
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                more.prepaint_at(at, window, cx);
            });
            drawn.push((more, mask));
        }
        if measured != Some(natural) {
            changes.push((ix, Some(natural), false));
        }
    }
    if changes.is_empty() {
        scroll_to_heading(editor, &style, line_height, window, cx);
    }
    (drawn, changes)
}

/// Lays `element` out as big as it is at `at`, clipped to `mask`, to draw.
fn draw_at(
    mut element: AnyElement,
    at: gpui::Point<Pixels>,
    mask: Bounds<Pixels>,
    drawn: &mut Vec<(AnyElement, Bounds<Pixels>)>,
    window: &mut Window,
    cx: &mut App,
) {
    let space = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
    element.layout_as_root(space, window, cx);
    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
        element.prepaint_at(at, window, cx);
    });
    drawn.push((element, mask));
}

/// Where the last frame drew `part` of the text: a box for each screen row
/// of it, up to `right` where the row wraps.
fn part_bounds(
    view: &mut EditorView,
    part: &Range<usize>,
    line_height: f32,
    right: Pixels,
) -> Vec<Bounds<Pixels>> {
    let rows: Vec<(Range<usize>, bool)> = {
        let (display, text) = (view.model().display(), view.model().text());
        let row = text.offset_to_point(part.start).row;
        let first = display.row_for_buffer_row(row);
        (first..display.row_count())
            .map(|at| display.row(at))
            .take_while(|shown| shown.buffer_row == row)
            .map(|shown| {
                let within = shown.range.start.max(part.start)..shown.range.end.min(part.end);
                (within, part.end > shown.range.end)
            })
            .filter(|(within, _)| !within.is_empty())
            .collect()
    };
    let mut boxes = Vec::new();
    for (within, wraps) in rows {
        // Inside the row: its ends may be drawn on the rows beside it.
        let inside = {
            let text = view.model().text().slice_to_string(within.clone());
            let mut ends = text.char_indices().map(|(at, _)| at);
            ends.nth(1).map_or(within.start, |at| within.start + at)
        };
        let (Some(inside), start, end) = (
            view.caret_bounds_at(inside),
            view.caret_bounds_at(within.start),
            view.caret_bounds_at(within.end),
        ) else {
            continue;
        };
        let here = |bounds: Option<Bounds<Pixels>>| {
            bounds.filter(|bounds| (bounds.top() - inside.top()).abs() < px(1.))
        };
        let left = here(start).map_or(inside.left(), |bounds| bounds.left());
        let end = match wraps {
            true => right,
            false => here(end).map_or(right, |bounds| bounds.left()),
        };
        let height = px(line_height);
        boxes.push(Bounds {
            origin: point(left, inside.center().y - height / 2.),
            size: size((end - left).max(px(0.)), height),
        });
    }
    boxes
}

/// The pane's active editor's rendered doc comments, while it reads,
/// drawn over their blocks as the editor's frame laid them out
/// ([`EditorView::reserved_blocks`]), clipped to the editor, as the pane
/// draws a peek ([`crate::peek::layer`]).
pub(crate) fn layer(pane: &Pane, cx: &Context<Pane>) -> Option<impl IntoElement + use<>> {
    let editor = pane.active_editor()?.clone();
    if pane.active_tab().is_some_and(|tab| tab.preview().is_some()) {
        return None;
    }
    let reading = readings(cx)?.editors.get(&editor.entity_id())?;
    let links = Links {
        pane: cx.weak_entity(),
        doc_path: reading.doc_path.clone(),
        root: reading.root.clone(),
    };
    let layer = canvas(
        move |bounds, window, cx| prepaint(&editor, &links, bounds.size.width, window, cx),
        |_, drawn, window, cx| {
            for (mut element, mask) in drawn {
                window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                    element.paint(window, cx)
                });
            }
        },
    );
    Some(layer.absolute().top_0().left_0().size_full())
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// The rows of the folds reading mode made in `editor`.
    pub(crate) fn made_folds(editor: &Entity<EditorView>, cx: &App) -> Vec<RangeInclusive<u32>> {
        let Some(reading) =
            readings(cx).and_then(|readings| readings.editors.get(&editor.entity_id()))
        else {
            return Vec::new();
        };
        resolve_folds(editor.read(cx).model(), &reading.folds)
    }

    /// The doc comments' blocks in `editor`: the row each is above, and its
    /// rows.
    pub(crate) fn doc_blocks(editor: &Entity<EditorView>, cx: &App) -> Vec<(u32, u32)> {
        (editor.read(cx).blocks().iter())
            .filter(|block| doc_index(block.id).is_some() && block.kind == HostBlockKind::Reserve)
            .map(|block| (block.above, block.rows))
            .collect()
    }

    /// Builds `editor`'s blocks and folds now, as a settled edit would.
    pub(crate) fn rebuild(editor: &Entity<EditorView>, cx: &mut App) {
        build(editor, cx);
    }

    /// Reads `editor` as if from new, its parse so late that the first
    /// build gave up on it: `true` if it did.
    pub(crate) fn give_up(editor: &Entity<EditorView>, cx: &mut App) -> bool {
        let id = editor.entity_id();
        if let Some(reading) = reading_mut(cx, id) {
            (reading.built, reading.scheduled) = (None, None);
        }
        build_try(editor, PARSE_TRIES, cx);
        reading_mut(cx, id).is_some_and(|reading| reading.unparsed)
    }

    /// Holds `editor`'s view at `line`, as if its comments there had just
    /// been rendered.
    pub(crate) fn hold(editor: &Entity<EditorView>, line: f32, cx: &mut App) {
        if let Some(reading) = reading_mut(cx, editor.entity_id()) {
            reading.keep_top = Some((Top { line, block: 0. }, KEEP_FRAMES));
        }
    }

    /// Follows a `#slug` link in doc comment `ix` of `editor`.
    pub(crate) fn follow(editor: &Entity<EditorView>, ix: usize, slug: &str, cx: &mut App) {
        go_to_heading(editor, ix, slug, cx);
    }
}
