//! Language injections: code in one language embedded in another, such as
//! a Markdown fence, an HTML `<script>` or a tagged JS template string.
//!
//! A language's injections query captures the embedded nodes as
//! `@injection.content`, and names their language either with
//! `#set! injection.language "name"` or by capturing a node whose text is the
//! name as `@injection.language`. Each injection is parsed as a layer: a tree
//! of the injected language over just the content's bytes, set with
//! [`Parser::set_included_ranges`]. The content's named child nodes, such as
//! the `> ` continuing a Markdown block quote, are left out unless the
//! pattern sets `injection.include-children`. A combined pattern that sets
//! `injection.include-gaps`, our own property, also takes the bytes of the
//! content's parent that no node covers: the line breaks a PHP heredoc's
//! scanner skips between its pieces. `injection.doc-prefix "///"`, also
//! ours, is for doc comments the host grammar makes one node per line, prefix
//! included, as C#'s `///` lines are: it injects only a content node whose
//! text starts with the prefix, but not, for a prefix ending in a repeated
//! character, with that character again (`////` isn't a `///` line, but
//! `//!!` is a `//!` one), leaves the prefix out of the layer, and
//! combines the node with the run of such siblings of its kind on the rows
//! straight before and after it, so a `<summary>` over three lines is one
//! layer. The layer keeps the line breaks between them, so a tag's name and
//! an attribute on the next line stay two words. Another node between them,
//! or a blank row, ends the run, so a plain `//` comment or the next
//! member's doc comment never joins.
//! `injection.line-prefix "*"`, ours too, leaves out a decorative prefix
//! starting the lines of the content, as a `/** */` comment's ` * ` lines
//! have, the blanks before it too: only when every line after the first has
//! it, so Markdown's own stars in an undecorated comment stay.
//! Layers can hold
//! injections of their own, up to [`MAX_DEPTH`] deep: Markdown's blocks hold
//! inline markup, which holds HTML, and a Markdown fence's Rust holds a doc
//! comment's list item, which holds its inline markup.
//!
//! `injection.combined` parses a pattern's matches as one layer. We combine a
//! content node with its siblings of the same kind, such as the pieces of one
//! template string around its `${…}`s, rather than with every match in the
//! file, so a layer never depends on which range is being highlighted.
//!
//! Only the injections overlapping the highlighted range are found and
//! parsed, within the same time budget as the query. Finding one checks the
//! deadline at every node it visits, as a template string can have
//! thousands of pieces, and so does each later step over its ranges or the
//! layers kept. What a step does between checks is bounded by size, not
//! time: an injection with more than [`MAX_LAYER_RANGES`] ranges stays
//! plain, a tree's injections past [`MAX_INJECTIONS`] are left plain, and at
//! most [`MAX_KEPT_LAYERS`] layers are kept. Their trees are kept
//! across edits, which [`Layers::edit`] applies to them as to the host tree.
//! Once the host is reparsed, a layer an edit touched is reparsed
//! incrementally from its old tree, and the others are used as they are. A
//! layer whose injection is gone is dropped when its bytes are next
//! highlighted, and one far from the recently highlighted ranges as soon as
//! it's far.
//!
//! An injected language whose query isn't compiled yet stays plain, and is
//! reported so the caller can compile it off the UI thread. Inside a layer's
//! ranges its highlights win, and bytes it leaves uncaptured keep the
//! host's, except `markup.raw`: a fence's code takes the editor's ink around
//! its keywords, and stays `markup.raw` only in a language we lack. Bytes it
//! clears with `@none` stay plain, as Scala's interpolated code does in a
//! PHP nowdoc. A language that isn't in this build, such as `regex` or
//! `jsdoc`, stays plain.

use std::{
    collections::{HashSet, VecDeque},
    ops::Range,
    time::Instant,
};

use fe_buffer::Text;
use tree_sitter::{
    CaptureQuantifier, InputEdit, Node, Query, QueryCursor, QueryCursorOptions, QueryError,
    StreamingIterator as _, Tree,
};

use crate::{
    Language,
    highlight::{Highlight, HighlightSpan, Painted, clip, overlay},
    language::{Injected, injected_language},
    runtime::ThreadParser,
    syntax::{
        chunks, for_each_query_root, highlight_query_finished, out_of_time, parse_text, until,
    },
};

/// How many layers deep injections nest.
const MAX_DEPTH: usize = 4;

/// Captured language names longer than this aren't looked up.
const MAX_NAME_LEN: usize = 32;

/// An injection with more ranges than this stays plain. Each step over its
/// ranges, from sorting them to tree-sitter installing them as a layer's
/// included ranges, is then bounded whatever the deadline.
const MAX_LAYER_RANGES: usize = 16 * 1024;

/// How many injections one highlight finds in a tree. Those past it stay
/// plain, bounding the matches collected and the combined parents hashed.
const MAX_INJECTIONS: usize = 4096;

/// How many layers are kept. A layer parsed with this many kept is used but
/// not kept, bounding each look through them for one to reuse.
const MAX_KEPT_LAYERS: usize = 1024;

/// How many recently highlighted ranges keep the layers near them. A frame
/// highlights one range per run of consecutive visible rows.
const RECENT_RANGES: usize = 8;

/// A node of an injected layer's tree, as [`crate::Syntax::injected_nodes`]
/// lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InjectedNode {
    /// The layer's language.
    pub language: &'static str,
    pub kind: String,
    /// Whether it's a named node of the grammar, not an anonymous token.
    pub named: bool,
    pub range: Range<usize>,
    /// The index in the list of the node's parent, if it has one in the list.
    pub parent: Option<usize>,
}

/// Bytes in a language other than the text around them, as
/// [`crate::Syntax::embedded_regions`] lists them: an injected layer's, such
/// as a Markdown fence's code or an HTML `<style>`'s CSS, or a template
/// language's islands, such as Blade's `{{ }}` and directives, between its
/// HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedRegion {
    /// The layer's language, or the template language's for its islands.
    pub language: &'static str,
    /// Sorted and apart, each cut to the range asked about.
    pub ranges: Vec<Range<usize>>,
}

/// What [`crate::Syntax::checked_embedded_regions`] found, and whether
/// it's all there is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmbeddedRegions {
    pub regions: Vec<EmbeddedRegion>,
    /// False when a template language's islands weren't all found in time:
    /// the regions are then none, and asking again goes on looking.
    pub complete: bool,
}

/// Injected languages that aren't a change of language to shade, wherever
/// they're injected: decoration on the text around them, as a comment's
/// doc markup, a regex or a format string's verbs are, or inline markup.
const UNSHADED: &[&str] = &[
    "comment",
    "format-brace",
    "format-py-percent",
    "jsdoc",
    "luadoc",
    "markdown_inline",
    "phpdoc",
    "printf",
    "printf-c",
    "regex",
    "rustdoc",
    "rustdoc_inline",
];

/// Languages that are part of another's family, each with the language it's
/// a part of: one injected into its family isn't a change of language.
const FAMILIES: &[(&str, &str)] = &[
    ("markdown_inline", "markdown"),
    ("php_only", "php"),
    ("rustdoc_inline", "rustdoc"),
    ("tsx", "typescript"),
];

/// The language `name` is a part of, or itself.
fn family(name: &str) -> &str {
    (FAMILIES.iter())
        .find(|(member, _)| *member == name)
        .map_or(name, |(_, family)| family)
}

/// Whether a layer of `language` injected into text of `context`, the
/// nearest language around it that's shaded or the host's, is shaded as
/// embedded: not one of [`UNSHADED`], not in a comment, and not of
/// `context`'s family.
fn shades(context: &str, language: &str, in_comment: bool) -> bool {
    !in_comment && !UNSHADED.contains(&language) && family(language) != family(context)
}

/// Adds `root` and, in order, its descendants that overlap `range`. Iterative,
/// as a tree can nest deeper than the stack.
fn collect_nodes(
    language: &'static str,
    root: Node,
    range: &Range<usize>,
    nodes: &mut Vec<InjectedNode>,
) {
    let mut cursor = root.walk();
    let mut parents: Vec<usize> = Vec::new();
    loop {
        let node = cursor.node();
        if node.start_byte() < range.end && node.end_byte() > range.start {
            nodes.push(InjectedNode {
                language,
                kind: node.kind().to_string(),
                named: node.is_named(),
                range: node.byte_range(),
                parent: parents.last().copied(),
            });
            if cursor.goto_first_child() {
                parents.push(nodes.len() - 1);
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            parents.pop();
        }
    }
}

/// A layer's language and the bytes it was parsed from.
#[cfg(test)]
pub(crate) type LayerKey = (&'static str, Vec<Range<usize>>);

/// What highlighting keeps between calls for injections.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Layers {
    kept: Vec<Layer>,
    /// Injected languages found without a compiled query, until taken by
    /// [`crate::Syntax::take_missing_languages`].
    pub(crate) missing: Vec<&'static str>,
    /// The ranges highlighted last, newest last.
    recent: VecDeque<Range<usize>>,
    /// Counts [`paint`] calls, to tell which layers the current one used.
    pass: u64,
    /// Each layer parsed, fresh or incrementally, in order.
    #[cfg(test)]
    pub(crate) parses: Vec<LayerKey>,
}

/// An injection's parsed tree, kept across edits.
#[cfg_attr(test, derive(Clone))]
struct Layer {
    language: &'static Language,
    /// The bytes it was parsed from, moved along by the edits since. Sorted
    /// and not empty.
    ranges: Vec<Range<usize>>,
    tree: Tree,
    /// Whether an edit has touched its bytes since it was parsed.
    edited: bool,
    /// The last [`Layers::pass`] that highlighted it.
    pass: u64,
    /// Whether [`Layers::regions`] lists it ([`shades`]).
    shaded: bool,
}

impl Layer {
    /// From the start of its first range to the end of its last.
    fn span(&self) -> Range<usize> {
        span(&self.ranges)
    }
}

impl Layers {
    /// Forgets every layer, keeping the missing languages: highlights
    /// already shown lack them.
    pub(crate) fn clear(&mut self) {
        self.kept.clear();
        self.recent.clear();
    }

    /// Applies `edit`, just applied to the host tree, to the layers it
    /// touches or moves, so they line up with the text again. Those it
    /// touches are reparsed when next highlighted after the host is.
    pub(crate) fn edit(&mut self, edit: &InputEdit) {
        let edited = edit.start_byte..edit.old_end_byte;
        for layer in &mut self.kept {
            let span = layer.span();
            if span.end < edited.start {
                continue;
            }
            // An edit between its ranges, such as inside a template
            // string's `${…}`, leaves its bytes as they were.
            layer.edited |= layer.ranges.iter().any(|range| touches(range, &edited));
            layer.tree.edit(edit);
            for range in &mut layer.ranges {
                *range = moved(range, edit);
            }
        }
        for range in &mut self.recent {
            *range = moved(range, edit);
        }
    }

    /// The nodes of the kept layers' trees that overlap `range`, each layer's
    /// in order of where they start, a parent before its children.
    pub(crate) fn nodes(&self, range: &Range<usize>) -> Vec<InjectedNode> {
        let mut nodes = Vec::new();
        for layer in &self.kept {
            if !layer.ranges.iter().any(|bytes| overlaps(bytes, range)) {
                continue;
            }
            collect_nodes(
                layer.language.name(),
                layer.tree.root_node(),
                range,
                &mut nodes,
            );
        }
        nodes
    }

    /// The shaded layers kept ([`shades`]) with bytes in `range`, each with
    /// those of its ranges, cut to `range`, sorted by where they start.
    pub(crate) fn regions(&self, range: &Range<usize>) -> Vec<EmbeddedRegion> {
        let mut regions: Vec<EmbeddedRegion> = (self.kept.iter())
            .filter(|layer| layer.shaded)
            .filter_map(|layer| {
                let ranges: Vec<_> = (layer.ranges.iter())
                    .filter(|bytes| overlaps(bytes, range))
                    .map(|bytes| bytes.start.max(range.start)..bytes.end.min(range.end))
                    .collect();
                (!ranges.is_empty()).then(|| EmbeddedRegion {
                    language: layer.language.name(),
                    ranges,
                })
            })
            .collect();
        regions.sort_by_key(|region| region.ranges[0].start);
        regions
    }

    /// The languages and ranges of the layers kept, sorted.
    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<LayerKey> {
        self.trees().into_iter().map(|(key, _)| key).collect()
    }

    /// The layers kept, sorted, with their trees as S-expressions.
    #[cfg(test)]
    pub(crate) fn trees(&self) -> Vec<(LayerKey, String)> {
        let mut trees: Vec<_> = self
            .kept
            .iter()
            .map(|layer| {
                let key = (layer.language.name(), layer.ranges.clone());
                (key, layer.tree.root_node().to_sexp())
            })
            .collect();
        trees.sort_by(|((a, a_ranges), _), ((b, b_ranges), _)| {
            (a_ranges.first().map(|range| range.start), a)
                .cmp(&(b_ranges.first().map(|range| range.start), b))
        });
        trees
    }

    /// Drops the layers that `range`, just highlighted, would have used but
    /// didn't, as their injections are gone: those with bytes in it, and
    /// those edited in or next to it. Then [`Layers::visited`].
    fn highlighted(&mut self, range: Range<usize>, complete: bool, host_parsed: bool) {
        let pass = self.pass;
        if complete && host_parsed {
            self.kept.retain(|layer| {
                layer.pass == pass
                    || !(layer.ranges.iter().any(|bytes| overlaps(bytes, &range))
                        || layer.edited && touches(&layer.span(), &range))
            });
        }
        self.visited(range);
    }

    /// Remembers `range` as highlighted, newest, whether just now or from
    /// a cached result, and drops the layers more than its length from it
    /// and the other recent ranges.
    pub(crate) fn visited(&mut self, range: Range<usize>) {
        self.recent.retain(|recent| *recent != range);
        if self.recent.len() == RECENT_RANGES {
            self.recent.pop_front();
        }
        self.recent.push_back(range);
        let recent = &self.recent;
        self.kept.retain(|layer| {
            let span = layer.span();
            recent.iter().any(|range| {
                let near = range.start.saturating_sub(range.len())..range.end + range.len();
                touches(&span, &near)
            })
        });
    }
}

/// A language's injections query, with the `#set!` properties of each of its
/// patterns.
pub(crate) struct InjectionQuery {
    query: Query,
    /// See [`Language::local_patterns`].
    local_patterns: bool,
    /// Capture indices of `@injection.content` and `@injection.language`.
    content: Option<u32>,
    language: Option<u32>,
    patterns: Vec<Pattern>,
    /// Each pattern's `injection.doc-prefix`, if it has one.
    doc_prefixes: Vec<Option<Box<str>>>,
    /// The template islands, if the query captures any.
    pub(crate) islands: Option<Islands>,
}

/// A template language's islands: the patterns of its injections query that
/// capture `@template.island` or `@template.text`, which injecting ignores.
///
/// A template language, such as Blade, Twig or PHP, has its own code in
/// islands among text in another language, HTML. It captures the islands'
/// nodes as `@template.island`, and may capture the text's as
/// `@template.text`: text inside an island, as PHP's HTML between `?>` and
/// `<?php` inside an `if` block, is cut out of it, and text holding one, as
/// Blade's HTML element around a `{{ }}`, is left as it is. With `@template.text`, a
/// file whose text is only blanks has no islands: a PHP file of code alone
/// is all one island, and nothing in it stands out. Without it, every file
/// has its islands.
pub(crate) struct Islands {
    query: Query,
    island: u32,
    text: Option<u32>,
}

#[derive(Default)]
struct Pattern {
    language: Option<Box<str>>,
    combined: bool,
    include_children: bool,
    include_gaps: bool,
    trim_delimiters: bool,
    /// `injection.line-prefix`: left out where it starts a line.
    line_prefix: Option<Box<str>>,
    /// Kinds of sibling that join a combined injection besides the content's.
    also_kinds: Vec<Box<str>>,
}

impl InjectionQuery {
    pub(crate) fn new(grammar: &tree_sitter::Language, source: &str) -> Result<Self, QueryError> {
        let mut query = Query::new(grammar, source)?;
        let island = query.capture_index_for_name("template.island");
        let text = query.capture_index_for_name("template.text");
        let uses = |ix: usize, capture: Option<u32>| {
            capture.is_some_and(|capture| {
                query.capture_quantifiers(ix)[capture as usize] != CaptureQuantifier::Zero
            })
        };
        let template: Vec<bool> = (0..query.pattern_count())
            .map(|ix| uses(ix, island) || uses(ix, text))
            .collect();
        let islands = match island {
            Some(island) => {
                let mut islands = Query::new(grammar, source)?;
                for (ix, template) in template.iter().enumerate() {
                    if !template {
                        islands.disable_pattern(ix);
                    }
                }
                Some(Islands {
                    query: islands,
                    island,
                    text,
                })
            }
            None => None,
        };
        for (ix, template) in template.iter().enumerate() {
            if *template {
                query.disable_pattern(ix);
            }
        }
        let patterns = (0..query.pattern_count())
            .map(|ix| {
                let mut pattern = Pattern::default();
                for property in query.property_settings(ix) {
                    match &*property.key {
                        "injection.language" => pattern.language = property.value.clone(),
                        "injection.combined" => pattern.combined = true,
                        "injection.include-children" => pattern.include_children = true,
                        "injection.include-gaps" => pattern.include_gaps = true,
                        "injection.trim-delimiters" => pattern.trim_delimiters = true,
                        "injection.line-prefix" => {
                            pattern.line_prefix =
                                property.value.clone().filter(|prefix| !prefix.is_empty());
                        }
                        "injection.combine-kinds" => {
                            pattern.also_kinds = (property.value.as_deref().unwrap_or_default())
                                .split_whitespace()
                                .map(Box::from)
                                .collect();
                        }
                        _ => {}
                    }
                }
                pattern
            })
            .collect();
        let doc_prefixes = (0..query.pattern_count())
            .map(|ix| {
                query
                    .property_settings(ix)
                    .iter()
                    .find(|property| &*property.key == "injection.doc-prefix")
                    .and_then(|property| property.value.clone())
                    .filter(|prefix| !prefix.is_empty())
            })
            .collect();
        Ok(Self {
            doc_prefixes,
            local_patterns: (0..query.pattern_count()).all(|ix| !query.is_pattern_non_local(ix)),
            content: query.capture_index_for_name("injection.content"),
            language: query.capture_index_for_name("injection.language"),
            patterns,
            islands,
            query,
        })
    }
}

/// How far the search for a template language's text has got
/// ([`Islands::search_text`]), kept between calls so it can go on where it
/// stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextSearch {
    /// The bytes before `from` have none, and the next query looks through
    /// `window` bytes more.
    Searching { from: usize, window: usize },
    /// Some was found, or the language captures none.
    Found,
    /// None, but blanks, in the whole tree.
    Absent,
}

impl Default for TextSearch {
    fn default() -> Self {
        Self::Searching {
            from: 0,
            window: TEXT_WINDOW,
        }
    }
}

/// How many bytes [`Islands::search_text`] first looks through a query, and
/// the least and most it narrows or widens to: narrower after a query that
/// ran out of time, so the next can finish, wider after one that didn't.
const TEXT_WINDOW: usize = 64 * 1024;
const MIN_TEXT_WINDOW: usize = 4 * 1024;
const MAX_TEXT_WINDOW: usize = 1024 * 1024;

impl Islands {
    /// The bytes of the islands in `tree` that `range` overlaps, less the
    /// template text inside them, with those only spaces or tabs apart
    /// joined, cut to `range`, sorted and apart. `None` if the query stopped
    /// short, by `deadline` or [`MAX_INJECTIONS`]: an island found could hold
    /// text not found yet, which mustn't be shaded as the island.
    pub(crate) fn find(
        &self,
        text: &Text,
        tree: &Tree,
        range: &Range<usize>,
        deadline: Option<Instant>,
    ) -> Option<Vec<Range<usize>>> {
        let (mut islands, mut cut) = (Vec::new(), Vec::new());
        let mut found = 0;
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let source = |node: Node| chunks(text, node.byte_range());
        let mut progress = |_: &_| until(deadline);
        let options = QueryCursorOptions::new().progress_callback(&mut progress);
        let mut matches =
            cursor.matches_with_options(&self.query, tree.root_node(), source, options);
        let mut finished = false;
        while found < MAX_INJECTIONS {
            let Some(matched) = matches.next() else {
                finished = true;
                break;
            };
            found += 1;
            for capture in matched.captures() {
                let bytes = capture.node.byte_range();
                if capture.index == self.island {
                    islands.push(bytes);
                } else if Some(capture.index) == self.text {
                    cut.push(bytes);
                }
            }
        }
        // The matches end early once the deadline passes, as they do at the
        // end.
        if !finished || out_of_time(deadline) {
            return None;
        }
        let islands = merge(islands);
        // Only the text inside an island: an HTML element can hold one.
        let cut: Vec<_> = (cut.into_iter())
            .filter(|text| {
                let at = islands.partition_point(|island| island.end < text.end);
                (islands.get(at)).is_some_and(|island| island.start <= text.start)
            })
            .collect();
        let islands = subtract(&islands, &merge(cut));
        // Those with only spaces or tabs between them read as one, as a
        // directive and its parameter: `@if ($x)`. Blanks next to text cut
        // out, as the line break after `?>`, are the text's.
        let mut joined: Vec<Range<usize>> = Vec::with_capacity(islands.len());
        for island in islands {
            let Some(island) = trim_blanks(text, island, deadline)? else {
                continue;
            };
            match joined.last_mut() {
                Some(last)
                    if chunks(text, last.end..island.start)
                        .all(|chunk| chunk.iter().all(|byte| matches!(byte, b' ' | b'\t'))) =>
                {
                    last.end = island.end;
                }
                _ => joined.push(island),
            }
        }
        Some(
            (joined.into_iter())
                .filter(|bytes| overlaps(bytes, range))
                .map(|bytes| bytes.start.max(range.start)..bytes.end.min(range.end))
                .collect(),
        )
    }

    /// Goes on with `search` for template text other than blanks in `tree`,
    /// from its start, a window of bytes a query, until it finds some, has
    /// looked through the whole tree, or `deadline` passes: then the search
    /// so far, to go on with next time. A language that captures no text has
    /// it [`TextSearch::Found`].
    pub(crate) fn search_text(
        &self,
        text: &Text,
        tree: &Tree,
        search: TextSearch,
        deadline: Option<Instant>,
    ) -> TextSearch {
        let Some(index) = self.text else {
            return TextSearch::Found;
        };
        let TextSearch::Searching {
            mut from,
            mut window,
        } = search
        else {
            return search;
        };
        let end = text.len().max(tree.root_node().end_byte());
        while from < end {
            if out_of_time(deadline) {
                return TextSearch::Searching { from, window };
            }
            let bytes = from..from.saturating_add(window).min(end);
            match self.text_in(text, tree, index, &bytes, deadline) {
                Some(true) => return TextSearch::Found,
                Some(false) => {
                    from = bytes.end;
                    window = (window * 2).min(MAX_TEXT_WINDOW);
                }
                None => {
                    window = (window / 2).max(MIN_TEXT_WINDOW);
                    return TextSearch::Searching { from, window };
                }
            }
        }
        TextSearch::Absent
    }

    /// Whether `bytes` of `tree` have template text, captured as `index`,
    /// other than blanks; `None` if `deadline` passed before the query
    /// finished. Only a capture's bytes in `bytes` are looked at, so a long
    /// node isn't read again for each window it reaches into.
    fn text_in(
        &self,
        text: &Text,
        tree: &Tree,
        index: u32,
        bytes: &Range<usize>,
        deadline: Option<Instant>,
    ) -> Option<bool> {
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(bytes.clone());
        let source = |node: Node| chunks(text, node.byte_range());
        let mut progress = |_: &_| until(deadline);
        let options = QueryCursorOptions::new().progress_callback(&mut progress);
        let mut matches =
            cursor.matches_with_options(&self.query, tree.root_node(), source, options);
        let blank = |node: Node| {
            let range = node.byte_range();
            let range = range.start.max(bytes.start)..range.end.min(bytes.end);
            chunks(text, range).all(|chunk| chunk.iter().all(u8::is_ascii_whitespace))
        };
        while let Some(matched) = matches.next() {
            if (matched.captures().iter())
                .any(|capture| capture.index == index && !blank(capture.node))
            {
                return Some(true);
            }
        }
        (!out_of_time(deadline)).then_some(false)
    }
}

/// How many bytes [`trim_blanks`] reads at a time, between deadline checks.
const TRIM_STEP: usize = 4096;

/// `range` without the ASCII whitespace at either end, `Some(None)` if
/// that leaves nothing, and `None` if `deadline` passed first. The blanks
/// are read a step at a time from each end, so a blank run, however long,
/// costs its length, and never leaves blanks in the island on its way.
fn trim_blanks(
    text: &Text,
    mut range: Range<usize>,
    deadline: Option<Instant>,
) -> Option<Option<Range<usize>>> {
    'start: while range.start < range.end {
        if out_of_time(deadline) {
            return None;
        }
        let step = range.start..range.end.min(range.start.saturating_add(TRIM_STEP));
        for chunk in chunks(text, step.clone()) {
            match chunk.iter().position(|byte| !byte.is_ascii_whitespace()) {
                Some(at) => {
                    range.start += at;
                    break 'start;
                }
                None => range.start += chunk.len(),
            }
        }
        range.start = range.start.max(step.end);
    }
    while range.start < range.end {
        if out_of_time(deadline) {
            return None;
        }
        // From a char's start, as `chunks` reads it, so offsets line up.
        let from = range.end.saturating_sub(TRIM_STEP).max(range.start);
        let step = text
            .clip_offset(from, fe_buffer::Bias::Left)
            .max(range.start)..range.end;
        let bytes: Vec<u8> = chunks(text, step.clone()).flatten().copied().collect();
        match bytes.iter().rposition(|byte| !byte.is_ascii_whitespace()) {
            Some(at) => {
                range.end = step.start + at + 1;
                break;
            }
            None => range.end = step.start,
        }
    }
    Some((!range.is_empty()).then_some(range))
}

/// `ranges` sorted, with those that overlap or meet joined.
fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges.into_iter().filter(|range| !range.is_empty()) {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// The bytes of `ranges` not in `cut`, both sorted and apart.
fn subtract(ranges: &[Range<usize>], cut: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut left = Vec::new();
    let mut next = 0;
    for range in ranges {
        let mut from = range.start;
        // The cuts ending before this range ends can't reach a later one.
        while next < cut.len() && cut[next].end <= from {
            next += 1;
        }
        let mut at = next;
        while at < cut.len() && cut[at].start < range.end {
            if cut[at].start > from {
                left.push(from..cut[at].start);
            }
            from = from.max(cut[at].end);
            at += 1;
        }
        if from < range.end {
            left.push(from..range.end);
        }
    }
    left
}

/// `spans` without the bytes of `ranges`, sorted and apart, in those that are
/// `markup.raw`.
fn uncover_raw(spans: Vec<Painted>, ranges: &[Range<usize>]) -> Vec<Painted> {
    let raw = Highlight::from_capture("markup.raw");
    let mut left = Vec::with_capacity(spans.len());
    for span in spans {
        if span.highlight != raw {
            left.push(span);
            continue;
        }
        let first = ranges.partition_point(|range| range.end <= span.range.start);
        let parts = subtract(std::slice::from_ref(&span.range), &ranges[first..]);
        left.extend(parts.into_iter().map(|range| HighlightSpan {
            range,
            highlight: span.highlight,
        }));
    }
    left
}

/// The tree that layers are injected into.
pub(crate) struct Host<'a> {
    pub(crate) language: &'a Language,
    pub(crate) text: &'a Text,
    pub(crate) tree: &'a Tree,
    /// Whether `tree` is parsed from `text`. If it's only been edited to
    /// match, so are the injections found in it, and layers that edits
    /// touched are used as they are, not reparsed, like the host tree.
    pub(crate) parsed: bool,
}

/// `spans`, the highlights of the host tree in `range`, with the highlights
/// of the layers injected into it painted over them. Layers are taken from
/// `layers` or parsed and added to it, and languages whose queries aren't
/// compiled yet are added to its missing ones.
///
/// Also returns `markup`, the host's markup captures, with the layers' after
/// them ([`crate::Highlights::markup`]), and whether every injection
/// overlapping `range` was highlighted,
/// or may be next time: one isn't if finding or parsing it ran out of time
/// before `deadline`, or its language is missing. And whether any was skipped
/// for good, as another try wouldn't highlight it either, by a limit on how
/// many there are or how deep they nest, or a grammar that can't be set up.
pub(crate) fn paint(
    host: Host,
    range: Range<usize>,
    deadline: Option<Instant>,
    layers: &mut Layers,
    spans: Vec<Painted>,
    markup: Vec<HighlightSpan>,
) -> (Vec<Painted>, Vec<HighlightSpan>, bool, bool) {
    layers.pass += 1;
    if range.is_empty() {
        // Nothing to paint, but the layers edited at it are as unused as
        // if it weren't empty: those left when the whole text is deleted.
        layers.highlighted(range, true, host.parsed);
        return (spans, markup, true, false);
    }
    let mut painter = Painter {
        text: host.text,
        range: range.clone(),
        deadline,
        host_parsed: host.parsed,
        layers,
        parser: None,
        markup,
        complete: true,
        skipped: false,
    };
    let spans = painter.paint(
        host.language,
        host.tree,
        None,
        host.language.name(),
        1,
        spans,
    );
    let (markup, complete, skipped) = (painter.markup, painter.complete, painter.skipped);
    layers.highlighted(range, complete, host.parsed);
    (spans, markup, complete, skipped)
}

/// An injection found in a tree: the language of its content, and the
/// content's bytes, sorted.
struct Injection {
    language: &'static Language,
    ranges: Vec<Range<usize>>,
    /// Whether its content is a comment, or in one.
    in_comment: bool,
}

struct Painter<'a> {
    text: &'a Text,
    range: Range<usize>,
    deadline: Option<Instant>,
    host_parsed: bool,
    layers: &'a mut Layers,
    /// Shared by the layers parsed in one call.
    parser: Option<ThreadParser>,
    /// The markup captures found so far, each layer's within its ranges.
    markup: Vec<HighlightSpan>,
    complete: bool,
    /// Set when an injection was left out for good. Unlike `complete`, this
    /// doesn't keep the result from being cached: querying again each frame
    /// wouldn't find it, and would cost that for as long as it's on screen.
    skipped: bool,
}

impl Painter<'_> {
    /// `spans` with the highlights of `tree`'s injections painted over them.
    /// `parent` is the ranges `tree` was parsed from if it's a layer itself,
    /// at `depth - 1`. `context` is the language a layer injected here is
    /// shaded against ([`shades`]): `tree`'s, or, if `tree` isn't shaded, the
    /// one it was shaded against.
    fn paint(
        &mut self,
        language: &Language,
        tree: &Tree,
        parent: Option<&[Range<usize>]>,
        context: &'static str,
        depth: usize,
        mut spans: Vec<Painted>,
    ) -> Vec<Painted> {
        if depth > MAX_DEPTH {
            // What this layer would inject stays plain, if it injects anything.
            self.skipped |= language.injections.is_some();
            return spans;
        }
        for injection in self.find(language, tree, parent) {
            // Finding the injections may have run out of time, or the last
            // one's highlighting.
            if out_of_time(self.deadline) {
                self.complete = false;
                break;
            }
            let name = injection.language.name();
            let shaded = shades(context, name, injection.in_comment);
            let Some(layer) = self.layer(&injection, shaded) else {
                continue;
            };
            let dialect = match injection.language.name() {
                "printf" => Some(crate::verbs::Dialect::Go),
                "printf-c" => Some(crate::verbs::Dialect::C),
                "format-py-percent" => Some(crate::verbs::Dialect::PyPercent),
                "format-brace" => Some(crate::verbs::Dialect::Brace),
                _ => None,
            };
            let (own, finished) = if let Some(dialect) = dialect {
                self.verbs(&injection.ranges, dialect)
            } else {
                let (own, markup, finished) = highlight_query_finished(
                    injection.language,
                    self.text,
                    &layer,
                    self.range.clone(),
                    injection.language.local_patterns,
                    self.deadline,
                );
                self.markup.extend(clip(markup, &injection.ranges));
                (own, finished)
            };
            self.complete &= finished;
            let own = self.paint(
                injection.language,
                &layer,
                Some(&injection.ranges),
                if shaded { name } else { context },
                depth + 1,
                own,
            );
            // The layer's code is drawn as in a file of its language, so
            // the block it's in doesn't colour what it leaves uncaptured.
            spans = overlay(
                uncover_raw(spans, &injection.ranges),
                clip(own, &injection.ranges),
            );
        }
        spans
    }

    /// The format verbs in a `printf` or `printf-c` layer's `ranges` that touch the
    /// highlighted range, cut to it, found by [`crate::verbs`] rather than
    /// the C grammar's query. Each range is scanned from its start, a chunk
    /// at a time with only the scanner's phase carried across, so no
    /// directive is cut or rescanned however long, and the work between
    /// deadline checks is one chunk; it stops once past the highlighted range. False if
    /// the deadline passed first.
    fn verbs(
        &self,
        ranges: &[Range<usize>],
        dialect: crate::verbs::Dialect,
    ) -> (Vec<Painted>, bool) {
        let mut spans = Vec::new();
        for range in ranges {
            if range.end <= self.range.start || range.start >= self.range.end {
                continue;
            }
            let mut scanner = crate::verbs::Scanner::new(range.start, dialect);
            let mut found = Vec::new();
            for chunk in chunks(self.text, range.clone()) {
                if out_of_time(self.deadline) {
                    return (spans, false);
                }
                scanner.feed(chunk, &mut found);
                // Past the range, once no directive is left to finish.
                if scanner.offset() >= self.range.end && !scanner.open() {
                    break;
                }
            }
            spans.extend(clip(found, std::slice::from_ref(&self.range)));
        }
        (spans, true)
    }

    /// The injections in `tree` overlapping the range, in a language of
    /// this build, up to [`MAX_INJECTIONS`]. With `parent`, their content is
    /// cut to those ranges. If time runs out, the ones found so far.
    fn find(
        &mut self,
        language: &Language,
        tree: &Tree,
        parent: Option<&[Range<usize>]>,
    ) -> Vec<Injection> {
        let Some(query) = &language.injections else {
            return Vec::new();
        };
        let (text, deadline) = (self.text, self.deadline);
        // Each match's pattern, content nodes and language node.
        let mut matches = Vec::new();
        // Set once the deadline passes or the matches are capped. A split
        // tree can have a root per short statement, each queried too briefly
        // for tree-sitter's progress callback to check the deadline, so the
        // remaining roots are skipped rather than queried.
        let mut stopped = false;
        for_each_query_root(tree, &self.range, query.local_patterns, |cursor, node| {
            if stopped {
                return;
            }
            if out_of_time(deadline) {
                stopped = true;
                self.complete = false;
                return;
            }
            #[cfg(test)]
            QUERIED_ROOTS.set(QUERIED_ROOTS.get() + 1);
            let source = |node: Node| chunks(text, node.byte_range());
            let mut progress = |_: &_| until(deadline);
            let options = QueryCursorOptions::new().progress_callback(&mut progress);
            let mut iter = cursor.matches_with_options(&query.query, node, source, options);
            while matches.len() < MAX_INJECTIONS
                && let Some(found) = iter.next()
            {
                let captured = |ix| {
                    found
                        .captures()
                        .iter()
                        .filter(move |capture| Some(capture.index) == ix)
                        .map(|capture| capture.node)
                };
                let content: Vec<Node> = captured(query.content).collect();
                let name = captured(query.language).next();
                matches.push((found.pattern_index, content, name));
            }
            stopped |= matches.len() == MAX_INJECTIONS;
        });

        if matches.len() == MAX_INJECTIONS {
            self.skipped = true;
            log::debug!(
                "{}: found {MAX_INJECTIONS} injections in {:?}; any more stay plain",
                language.name(),
                self.range
            );
        }
        let mut injections = Vec::new();
        // The pattern and parent node of each combined injection so far.
        let mut combined = HashSet::new();
        for (pattern_ix, content, name) in matches {
            if out_of_time(deadline) {
                self.complete = false;
                break;
            }
            let pattern = &query.patterns[pattern_ix];
            let name = match (&pattern.language, name) {
                (Some(name), _) => name.to_string(),
                (None, Some(node)) if node.byte_range().len() <= MAX_NAME_LEN => {
                    chunks(text, node.byte_range())
                        .map(String::from_utf8_lossy)
                        .collect()
                }
                _ => continue,
            };
            let language = match injected_language(&name) {
                Injected::Ready(language) => language,
                Injected::Missing(name) => {
                    if !self.layers.missing.contains(&name) {
                        self.layers.missing.push(name);
                    }
                    self.complete = false;
                    continue;
                }
                Injected::Unknown => continue,
            };
            let mut ranges = Vec::new();
            let collected = match &query.doc_prefixes[pattern_ix] {
                Some(prefix) => DocRun {
                    text,
                    prefix: prefix.as_bytes(),
                    pattern_ix,
                    include_children: pattern.include_children,
                    deadline,
                }
                .add_all(&content, &mut combined, &mut ranges),
                None => match_ranges(
                    &content,
                    pattern_ix,
                    pattern,
                    &mut combined,
                    deadline,
                    &mut ranges,
                ),
            };
            match collected {
                Collected::All => {}
                Collected::TooMany => {
                    too_many(language);
                    self.skipped = true;
                    continue;
                }
                Collected::OutOfTime => {
                    self.complete = false;
                    break;
                }
            }
            if let Some(prefix) = &pattern.line_prefix {
                match strip_line_prefixes(text, &ranges, prefix.as_bytes(), deadline) {
                    Ok(stripped) => ranges = stripped,
                    Err(Collected::TooMany) => {
                        too_many(language);
                        self.skipped = true;
                        continue;
                    }
                    Err(_) => {
                        self.complete = false;
                        break;
                    }
                }
            }
            if pattern.trim_delimiters {
                ranges = ranges
                    .into_iter()
                    .filter_map(|range| trim_delimiters(text, range))
                    .collect();
                if ranges.is_empty() {
                    continue;
                }
            }
            // The nodes come in document order, so sorting only checks the
            // order, in time bounded by `MAX_LAYER_RANGES`.
            ranges.sort_by_key(|range| range.start);
            if let Some(parent) = parent {
                let Some(parts) = intersect(&ranges, parent, deadline) else {
                    self.complete = false;
                    break;
                };
                // Cutting adds at most a part per range of the parent's.
                if parts.len() > MAX_LAYER_RANGES {
                    too_many(language);
                    self.skipped = true;
                    continue;
                }
                ranges = parts;
            }
            // Sorted and disjoint, so the first to end after the range's
            // start is the only one that can overlap it.
            let first = ranges.partition_point(|range| range.end <= self.range.start);
            if ranges
                .get(first)
                .is_some_and(|range| range.start < self.range.end)
            {
                let comment = |node: Node| node.kind().contains("comment");
                let in_comment = (content.iter())
                    .any(|node| comment(*node) || node.parent().is_some_and(comment));
                injections.push(Injection {
                    language,
                    ranges,
                    in_comment,
                });
            }
        }
        // The query, too, may have stopped. Some injections may be missing:
        // the next call looks again, and finds the layers parsed so far kept.
        if out_of_time(deadline) {
            self.complete = false;
        }
        injections
    }

    /// The layer for `injection`: kept from an earlier call if parsed from
    /// the same bytes and not edited since, else parsed, incrementally from a
    /// kept layer that an edit touched at the same place. `None` if looking
    /// for it or parsing it ran out of time.
    fn layer(&mut self, injection: &Injection, shaded: bool) -> Option<Tree> {
        let layers = &mut *self.layers;
        let deadline = self.deadline;
        let pass = layers.pass;
        let language = injection.language;
        let span = span(&injection.ranges);
        // One kept with the same bytes, else the first edited at the same
        // place that this call hasn't used: injections at the same place,
        // such as nested template strings, each keep their own.
        let (mut exact, mut near) = (None, None);
        for (ix, layer) in layers.kept.iter().enumerate() {
            // Comparing ranges is bounded by `MAX_LAYER_RANGES`.
            if out_of_time(deadline) {
                self.complete = false;
                return None;
            }
            if !std::ptr::eq(layer.language, language) {
                continue;
            }
            if !layer.edited && layer.ranges == injection.ranges {
                exact = Some(ix);
                break;
            }
            if near.is_none() && layer.edited && layer.pass != pass && touches(&layer.span(), &span)
            {
                near = Some(ix);
            }
        }
        let kept = exact.or(near);
        if let Some(ix) = kept {
            let layer = &mut layers.kept[ix];
            layer.pass = pass;
            layer.shaded = shaded;
            if exact.is_some() || !self.host_parsed {
                return Some(layer.tree.clone());
            }
        }
        let text = self.text;
        let point = |offset| {
            let point = text.offset_to_point(offset);
            tree_sitter::Point::new(point.row as usize, point.column as usize)
        };
        let mut ranges = Vec::with_capacity(injection.ranges.len());
        for range in &injection.ranges {
            if out_of_time(deadline) {
                self.complete = false;
                return None;
            }
            ranges.push(tree_sitter::Range {
                start_byte: range.start,
                end_byte: range.end,
                start_point: point(range.start),
                end_point: point(range.end),
            });
        }
        let parser = self.parser.get_or_insert_with(ThreadParser::take);
        // Only a WebAssembly grammar's store can fail, which leaves the
        // layer plain.
        if parser.set_language(language).is_err() {
            self.skipped = true;
            return None;
        }
        // Sorted, disjoint and non-empty, as tree-sitter requires.
        if parser.set_included_ranges(&ranges).is_err() {
            self.skipped = true;
            return None;
        }
        let old = kept.map(|ix| &layers.kept[ix].tree);
        let Some(tree) = parse_text(parser, text, old, || out_of_time(deadline)) else {
            // Start the next parse afresh instead of resuming this one.
            parser.reset();
            self.complete = false;
            return None;
        };
        #[cfg(test)]
        layers
            .parses
            .push((language.name(), injection.ranges.clone()));
        let layer = Layer {
            language,
            ranges: injection.ranges.clone(),
            tree: tree.clone(),
            edited: false,
            pass,
            shaded,
        };
        match kept {
            Some(ix) => layers.kept[ix] = layer,
            None if layers.kept.len() < MAX_KEPT_LAYERS => layers.kept.push(layer),
            None => log::debug!("{MAX_KEPT_LAYERS} layers kept; not keeping another"),
        }
        Some(tree)
    }
}

/// How collecting an injection's ranges ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Collected {
    All,
    /// It has more than [`MAX_LAYER_RANGES`].
    TooMany,
    OutOfTime,
}

/// Adds the bytes of a match's `content` nodes to `ranges`, each combined
/// with its siblings of the same kind if the pattern says so and `combined`
/// doesn't already hold its parent, and with the parent's bytes outside its
/// children if the pattern includes gaps. Stops, with only some added, if
/// `deadline` passes first or there are too many: the deadline is checked at
/// every node visited, as a template string can hold thousands of pieces.
fn match_ranges(
    content: &[Node],
    pattern_ix: usize,
    pattern: &Pattern,
    combined: &mut HashSet<(usize, usize)>,
    deadline: Option<Instant>,
    ranges: &mut Vec<Range<usize>>,
) -> Collected {
    for &node in content {
        if out_of_time(deadline) {
            return Collected::OutOfTime;
        }
        let parent = node.parent().filter(|_| pattern.combined);
        let Some(parent) = parent else {
            match content_ranges(node, pattern.include_children, deadline, ranges) {
                Collected::All => continue,
                stopped => return stopped,
            }
        };
        if !combined.insert((pattern_ix, parent.id())) {
            continue;
        }
        // The end of the last sibling, where the next gap starts.
        let mut end = parent.start_byte();
        let gap = |end: usize, start: usize, ranges: &mut Vec<Range<usize>>| {
            if pattern.include_gaps && end < start && !push(ranges, end..start) {
                Collected::TooMany
            } else {
                Collected::All
            }
        };
        let mut cursor = parent.walk();
        for sibling in parent.children(&mut cursor) {
            let collected = match gap(end, sibling.start_byte(), ranges) {
                Collected::All
                    if sibling.kind_id() == node.kind_id()
                        || pattern
                            .also_kinds
                            .iter()
                            .any(|kind| **kind == *sibling.kind()) =>
                {
                    content_ranges(sibling, pattern.include_children, deadline, ranges)
                }
                Collected::All if out_of_time(deadline) => Collected::OutOfTime,
                collected => collected,
            };
            end = end.max(sibling.end_byte());
            if collected != Collected::All {
                return collected;
            }
        }
        match gap(end, parent.end_byte(), ranges) {
            Collected::All => {}
            stopped => return stopped,
        }
    }
    Collected::All
}

/// How [`Painter::find`] collects the ranges of a pattern with an
/// `injection.doc-prefix`, in place of [`match_ranges`].
struct DocRun<'a> {
    text: &'a Text,
    prefix: &'a [u8],
    pattern_ix: usize,
    include_children: bool,
    deadline: Option<Instant>,
}

impl DocRun<'_> {
    /// Whether `node` is a doc line: its text starts with the prefix. A
    /// prefix ending in a byte repeated, as `///` does, mustn't be followed
    /// by that byte again: `////` is a plain comment. One that doesn't, as
    /// `//!`, may: `//!!` is a doc line, its text starting `!`.
    fn is_line(&self, node: Node) -> bool {
        let start = node.start_byte();
        let end = node.end_byte().min(start + self.prefix.len() + 1);
        let head: Vec<u8> = chunks(self.text, start..end).flatten().copied().collect();
        let repeated = match self.prefix {
            [.., before, last] => before == last,
            _ => false,
        };
        head.starts_with(self.prefix)
            && !(repeated && head.get(self.prefix.len()) == self.prefix.last())
    }

    /// [`DocRun::add`] for each of a match's `content` nodes.
    fn add_all(
        &self,
        content: &[Node],
        combined: &mut HashSet<(usize, usize)>,
        ranges: &mut Vec<Range<usize>>,
    ) -> Collected {
        for &node in content {
            match self.add(node, combined, ranges) {
                Collected::All => {}
                stopped => return stopped,
            }
        }
        Collected::All
    }

    /// Adds the bytes after the prefix of the run of doc lines holding
    /// `node`: its siblings of its kind that are doc lines, each on the row
    /// after the last, with no other node between. Each line but the run's
    /// last keeps its line break, so a layer's words don't join across
    /// lines. Nothing if `node` isn't a doc line, or `combined` holds it, as
    /// an earlier match's run took it; the run's lines go in `combined`.
    fn add(
        &self,
        node: Node,
        combined: &mut HashSet<(usize, usize)>,
        ranges: &mut Vec<Range<usize>>,
    ) -> Collected {
        if combined.contains(&(self.pattern_ix, node.id())) || !self.is_line(node) {
            return Collected::All;
        }
        let run = match node.parent() {
            None => vec![node],
            Some(parent) => match self.run_in(parent, node) {
                Some(run) => run,
                None => return Collected::OutOfTime,
            },
        };
        let mut lines = run.into_iter().peekable();
        while let Some(line) = lines.next() {
            combined.insert((self.pattern_ix, line.id()));
            let collected = content_ranges_after(
                line,
                self.prefix.len(),
                self.include_children,
                self.deadline,
                ranges,
            );
            if collected != Collected::All {
                return collected;
            }
            let Some(next) = lines.peek() else {
                break;
            };
            // From the line's end to the start of the next one's row: none if
            // the line's node takes its break itself, as Rust's does.
            let row_start = next
                .start_byte()
                .saturating_sub(next.start_position().column);
            if line.end_byte() < row_start && !push(ranges, line.end_byte()..row_start) {
                return Collected::TooMany;
            }
        }
        Collected::All
    }

    /// The run of doc lines among `parent`'s children that holds `node`, in
    /// order, or none if `node` isn't one of them. `None` if the deadline
    /// passes first: it's checked at each child visited.
    ///
    /// The children are walked forward from a few rows before `node`, twice
    /// as many each time the run turns out to start further back, so the work
    /// grows with the run's length, not with how many children come before
    /// it. Not by [`Node::prev_sibling`], which looks for the node from its
    /// parent's start on every call.
    fn run_in<'tree>(&self, parent: Node<'tree>, node: Node<'tree>) -> Option<Vec<Node<'tree>>> {
        let row = node.start_position().row;
        let mut cursor = parent.walk();
        let mut back = 1;
        'wider: loop {
            let from_row = row.saturating_sub(back);
            let from = self
                .text
                .point_to_offset(fe_buffer::Point::new(from_row as u32, 0));
            let mut run: Vec<Node> = Vec::new();
            let mut found = false;
            cursor.reset(parent);
            let mut more = cursor.goto_first_child_for_byte(from).is_some();
            while more {
                if out_of_time(self.deadline) {
                    return None;
                }
                #[cfg(test)]
                RUN_SIBLINGS.set(RUN_SIBLINGS.get() + 1);
                let sibling = cursor.node();
                let line = sibling.kind_id() == node.kind_id() && self.is_line(sibling);
                let next_row = run
                    .last()
                    .is_some_and(|last| last_row(*last) + 1 == sibling.start_position().row);
                if !(line && next_row) {
                    if found {
                        break;
                    }
                    run.clear();
                }
                if line {
                    run.push(sibling);
                    if sibling.id() == node.id() {
                        found = true;
                        // A run first seen below `from_row` starts there: a
                        // line on the row before would end after `from`, and
                        // have been walked. Else it may start further back.
                        if from_row > 0 && run[0].start_position().row <= from_row {
                            back *= 2;
                            continue 'wider;
                        }
                    }
                }
                more = cursor.goto_next_sibling();
            }
            if !found {
                run.clear();
            }
            return Some(run);
        }
    }
}

/// `ranges` without the decorative `prefix` starting their lines, when the
/// content is decorated: every line after the first that isn't blank
/// starts, past its blanks, with `prefix` and then a blank or its end, as a
/// `/** */` comment's ` * ` lines do. Then those blanks and the prefix are
/// left out, so ` * - item` is ` - item`. Otherwise the ranges are kept
/// whole, and the stars of `**bold**`, `*slanted*` or a `* item` starting a
/// line of an undecorated comment are its Markdown's.
///
/// The text is read a chunk at a time, the deadline checked at each, so a
/// long comment costs no more between checks than a short one. Fails if the
/// deadline passes first, or there'd be more than [`MAX_LAYER_RANGES`].
fn strip_line_prefixes(
    text: &Text,
    ranges: &[Range<usize>],
    prefix: &[u8],
    deadline: Option<Instant>,
) -> Result<Vec<Range<usize>>, Collected> {
    /// Where the scan is in a line.
    #[derive(Clone, Copy)]
    enum At {
        /// In a line's text, or the first line's: on to its break.
        Text,
        /// In the blanks starting the line at `line`.
        Blanks { line: usize },
        /// `matched` bytes into a prefix after the blanks.
        Prefix { line: usize, matched: usize },
        /// Past a whole prefix ending at `end`: decorative if a blank or the
        /// line's end follows.
        After { line: usize, end: usize },
    }
    let is_blank = |byte: u8| matches!(byte, b' ' | b'\t' | b'\r');
    // The blanks and prefix of each decorated line, in order.
    let mut cuts: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        let mut at = At::Text;
        let mut pos = range.start;
        for chunk in chunks(text, range.clone()) {
            if out_of_time(deadline) {
                return Err(Collected::OutOfTime);
            }
            for &byte in chunk {
                at = match at {
                    At::Text if byte == b'\n' => At::Blanks { line: pos + 1 },
                    At::Text => At::Text,
                    At::Blanks { .. } if byte == b'\n' => At::Blanks { line: pos + 1 },
                    At::Blanks { line } if is_blank(byte) => At::Blanks { line },
                    At::Blanks { line } if byte == prefix[0] => match prefix.len() {
                        1 => At::After { line, end: pos + 1 },
                        _ => At::Prefix { line, matched: 1 },
                    },
                    At::Prefix { line, matched } if byte == prefix[matched] => {
                        match matched + 1 == prefix.len() {
                            true => At::After { line, end: pos + 1 },
                            false => At::Prefix {
                                line,
                                matched: matched + 1,
                            },
                        }
                    }
                    At::After { line, end } if is_blank(byte) || byte == b'\n' => {
                        if cuts.len() == MAX_LAYER_RANGES {
                            return Err(Collected::TooMany);
                        }
                        cuts.push(line..end);
                        match byte {
                            b'\n' => At::Blanks { line: pos + 1 },
                            _ => At::Text,
                        }
                    }
                    // A line of text, or a star of its Markdown's.
                    At::Blanks { .. } | At::Prefix { .. } | At::After { .. } => {
                        return Ok(ranges.to_vec());
                    }
                };
                pos += 1;
            }
        }
        match at {
            At::After { line, end } => cuts.push(line..end),
            At::Prefix { .. } => return Ok(ranges.to_vec()),
            At::Text | At::Blanks { .. } => {}
        }
    }
    // The ranges less the cuts, which are sorted and inside them.
    let mut stripped = Vec::with_capacity(ranges.len() + cuts.len());
    let mut cuts = cuts.into_iter().peekable();
    for range in ranges {
        let mut start = range.start;
        while let Some(cut) = cuts.next_if(|cut| cut.start < range.end) {
            if start < cut.start && !push(&mut stripped, start..cut.start) {
                return Err(Collected::TooMany);
            }
            start = start.max(cut.end);
        }
        if start < range.end && !push(&mut stripped, start..range.end) {
            return Err(Collected::TooMany);
        }
    }
    Ok(stripped)
}

/// The row `node`'s text ends on: a node that takes its line break, as a
/// Rust `///` comment does, ends at the start of the next row, but is on
/// the row before.
fn last_row(node: Node) -> usize {
    let (start, end) = (node.start_position(), node.end_position());
    if end.column == 0 && end.row > start.row {
        end.row - 1
    } else {
        end.row
    }
}

/// The longest delimited pattern `trim_delimiters` reads.
const MAX_DELIMITED: usize = 4096;

/// `range`, a PHP-style delimited pattern `/body/flags`, cut to `body`. The
/// delimiter is the first byte, any punctuation but a backslash, and closes
/// at its last occurrence (a bracket at its partner); a first byte that isn't
/// one, a missing close, or text after it other than letters leaves `None`.
fn trim_delimiters(text: &Text, range: Range<usize>) -> Option<Range<usize>> {
    if range.len() < 2 || range.len() > MAX_DELIMITED {
        return None;
    }
    let bytes: Vec<u8> = chunks(text, range.clone()).flatten().copied().collect();
    let open = *bytes.first()?;
    if !open.is_ascii_punctuation() || open == b'\\' {
        return None;
    }
    let close = match open {
        b'(' => b')',
        b'{' => b'}',
        b'[' => b']',
        b'<' => b'>',
        other => other,
    };
    let end = bytes
        .iter()
        .rposition(|&b| b == close)
        .filter(|&at| at > 0)?;
    bytes[end + 1..]
        .iter()
        .all(u8::is_ascii_alphabetic)
        .then(|| range.start + 1..range.start + end)
}

/// Adds `range` to `ranges`, extending the last if it ends where `range`
/// starts. False if that would grow `ranges` past [`MAX_LAYER_RANGES`].
fn push(ranges: &mut Vec<Range<usize>>, range: Range<usize>) -> bool {
    if let Some(last) = ranges.last_mut()
        && last.end == range.start
    {
        last.end = range.end;
    } else if ranges.len() == MAX_LAYER_RANGES {
        return false;
    } else {
        ranges.push(range);
    }
    true
}

/// Adds `node`'s bytes to `ranges`, leaving out its named children's unless
/// `include_children`. Anonymous children are the host grammar's view of the
/// content's own punctuation, so they stay. Stops, with only some added, if
/// `deadline` passes first or `ranges` would grow past [`MAX_LAYER_RANGES`].
fn content_ranges(
    node: Node,
    include_children: bool,
    deadline: Option<Instant>,
    ranges: &mut Vec<Range<usize>>,
) -> Collected {
    content_ranges_after(node, 0, include_children, deadline, ranges)
}

/// [`content_ranges`] without `node`'s first `skip` bytes.
fn content_ranges_after(
    node: Node,
    skip: usize,
    include_children: bool,
    deadline: Option<Instant>,
    ranges: &mut Vec<Range<usize>>,
) -> Collected {
    if out_of_time(deadline) {
        return Collected::OutOfTime;
    }
    let mut start = (node.start_byte() + skip).min(node.end_byte());
    if !include_children {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if out_of_time(deadline) {
                return Collected::OutOfTime;
            }
            if start < child.start_byte() && !push(ranges, start..child.start_byte()) {
                return Collected::TooMany;
            }
            start = start.max(child.end_byte());
        }
    }
    if start < node.end_byte() && !push(ranges, start..node.end_byte()) {
        return Collected::TooMany;
    }
    Collected::All
}

/// Notes that an injection of `language` stays plain for having too many
/// ranges. Leaving it plain is no less complete: it would be every time.
fn too_many(language: &Language) {
    log::debug!(
        "{}: an injection with over {MAX_LAYER_RANGES} ranges stays plain",
        language.name()
    );
}

/// From the start of the first of `ranges` to the end of the last.
fn span(ranges: &[Range<usize>]) -> Range<usize> {
    let start = ranges.first().map_or(0, |range| range.start);
    start..ranges.last().map_or(start, |range| range.end)
}

/// Whether `a` and `b` share a byte.
fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Whether `a` and `b` share a byte or meet, so that an edit at one could
/// change what the other holds.
fn touches(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && b.start <= a.end
}

/// `range` after `edit`, as tree-sitter moves a tree's included ranges: the
/// bytes after the edit move with it, and those it replaced collapse to its
/// start.
fn moved(range: &Range<usize>, edit: &InputEdit) -> Range<usize> {
    let offset = |offset: usize| {
        if offset >= edit.old_end_byte {
            offset - edit.old_end_byte + edit.new_end_byte
        } else {
            offset.min(edit.start_byte)
        }
    };
    offset(range.start)..offset(range.end)
}

/// The non-empty parts of `ranges` inside `within`. Both are sorted and
/// don't overlap. `None` if `deadline` passes first: it's checked at each
/// of `ranges`, and the time between checks is bounded by `within`'s length.
fn intersect(
    ranges: &[Range<usize>],
    within: &[Range<usize>],
    deadline: Option<Instant>,
) -> Option<Vec<Range<usize>>> {
    let mut parts = Vec::new();
    let mut first = 0;
    for range in ranges {
        if out_of_time(deadline) {
            return None;
        }
        while within
            .get(first)
            .is_some_and(|outer| outer.end <= range.start)
        {
            first += 1;
        }
        for outer in within[first..]
            .iter()
            .take_while(|outer| outer.start < range.end)
        {
            let part = range.start.max(outer.start)..range.end.min(outer.end);
            if !part.is_empty() {
                parts.push(part);
            }
        }
    }
    Some(parts)
}

#[cfg(test)]
thread_local! {
    /// How many query roots [`Painter::find`] has queried on this thread.
    static QUERIED_ROOTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many children `DocRun::run_in` has visited on this thread.
    static RUN_SIBLINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, feature = "csharp", feature = "xml"))]
#[path = "injection/doc_prefix_tests.rs"]
mod doc_prefix_tests;
#[cfg(test)]
mod root_traversal_tests;
#[cfg(test)]
mod tests;

/// Template islands cut short: never an island over text not yet found
/// (T476 F3), and a search for the template's text that runs out of time
/// goes on later rather than answering none (F2). HTML stands in for a
/// template language: the whole document is the island and its text the
/// template text, as PHP's query has it.
#[cfg(all(test, feature = "html"))]
mod island_tests {
    use std::time::{Duration, Instant};

    use fe_buffer::Text;
    use tree_sitter::{Parser, Tree};

    use super::{InjectionQuery, Islands, TextSearch};
    use crate::syntax::{DEADLINE_AFTER, DEADLINE_CHECKS};

    fn islands() -> Islands {
        let grammar = &crate::language_by_name("html").unwrap().grammar;
        let query = "(document) @template.island\n(text) @template.text\n";
        (InjectionQuery::new(grammar, query).unwrap().islands).expect("islands")
    }

    fn parse(source: &str) -> (Text, Tree) {
        let mut parser = Parser::new();
        let grammar = &crate::language_by_name("html").unwrap().grammar;
        parser.set_language(grammar).unwrap();
        (Text::new(source), parser.parse(source, None).unwrap())
    }

    /// Runs `f` with every deadline passing after `after` checks.
    fn with_deadline_after<T>(after: usize, f: impl FnOnce() -> T) -> T {
        DEADLINE_CHECKS.set(0);
        DEADLINE_AFTER.set(after);
        let result = f();
        DEADLINE_AFTER.set(usize::MAX);
        result
    }

    fn far() -> Option<Instant> {
        Instant::now().checked_add(Duration::from_secs(3600))
    }

    #[test]
    fn islands_found_short_are_none_never_over_text() {
        let source = "<p>one</p>\n<div>\n  <p>two</p>\n</div>\n<p>three</p>\n";
        let (text, tree) = parse(source);
        let islands = islands();
        let whole = islands
            .find(&text, &tree, &(0..source.len()), far())
            .unwrap();
        let shown: Vec<_> = whole.iter().map(|range| &source[range.clone()]).collect();
        assert_eq!(
            shown,
            ["<p>", "</p>\n<div>\n  <p>", "</p>\n</div>\n<p>", "</p>"]
        );
        // However early the deadline passes: all of them, or none.
        let mut cut_short = 0;
        for after in 0..64 {
            let found = with_deadline_after(after, || {
                islands.find(&text, &tree, &(0..source.len()), far())
            });
            match found {
                None => cut_short += 1,
                Some(found) => assert_eq!(found, whole, "after {after} checks"),
            }
        }
        assert!(cut_short > 0, "a deadline cut some short");
    }

    #[test]
    fn long_blanks_next_to_text_are_trimmed_whole() {
        // Far more blanks than one step reads, either side of the text.
        let blanks = " \n".repeat(6000);
        let source = format!("<p>{blanks}one{blanks}</p>\n");
        let (text, tree) = parse(&source);
        let islands = islands();
        let found = islands
            .find(&text, &tree, &(0..source.len()), far())
            .unwrap();
        let shown: Vec<_> = found.iter().map(|range| &source[range.clone()]).collect();
        assert_eq!(shown, ["<p>", "</p>"]);
        // Out of time partway through the blanks: none, never an island
        // over some of them.
        for after in 0..64 {
            let found = with_deadline_after(after, || {
                islands.find(&text, &tree, &(0..source.len()), far())
            });
            if let Some(found) = found {
                let shown: Vec<_> = found.iter().map(|range| &source[range.clone()]).collect();
                assert_eq!(shown, ["<p>", "</p>"], "after {after} checks");
            }
        }
    }

    #[test]
    fn a_text_search_out_of_time_goes_on_later() {
        // The text comes after a run of elements with none.
        let source = format!("{}<p>x</p>\n", "<br>\n".repeat(4000));
        let (text, tree) = parse(&source);
        let islands = islands();
        assert_eq!(
            islands.search_text(&text, &tree, TextSearch::default(), far()),
            TextSearch::Found
        );
        // Out of time before the first capture: still searching, from where
        // it stopped, never none.
        let mut search = with_deadline_after(0, || {
            islands.search_text(&text, &tree, TextSearch::default(), far())
        });
        assert!(matches!(search, TextSearch::Searching { .. }), "{search:?}");
        // More time each try, till a window's query can finish.
        let mut tries = 0;
        for after in 1..1000 {
            tries += 1;
            search =
                with_deadline_after(after, || islands.search_text(&text, &tree, search, far()));
            assert_ne!(search, TextSearch::Absent, "after {after} checks");
            if search == TextSearch::Found {
                break;
            }
        }
        assert_eq!(search, TextSearch::Found);
        assert!(tries > 1, "it went on from where it stopped");

        // Only blanks: none, once it has looked through it all.
        let blank = "<br>\n  <hr>\n".repeat(4000);
        let (text, tree) = parse(&blank);
        let mut search = with_deadline_after(1, || {
            islands.search_text(&text, &tree, TextSearch::default(), far())
        });
        assert!(matches!(search, TextSearch::Searching { .. }), "{search:?}");
        while matches!(search, TextSearch::Searching { .. }) {
            search = islands.search_text(&text, &tree, search, far());
        }
        assert_eq!(search, TextSearch::Absent);
    }
}
