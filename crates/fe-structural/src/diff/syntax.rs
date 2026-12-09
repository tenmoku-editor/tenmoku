//! A side's syntax tree lowered for diffing: lists and atoms in an arena,
//! each node with a structural hash that ignores positions and whitespace.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use fe_syntax::Language;
use tree_sitter::{Node as TsNode, Tree};

use super::{Fallback, Limits};

/// What an atom is, for the hash and for how a later pass treats it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AtomKind {
    Normal,
    Comment,
    String,
    /// An `ERROR` node's text, whole.
    Error,
}

#[derive(Clone, Debug)]
pub(crate) enum Shape {
    /// A node with children: its brackets, when its first and last children
    /// are a matching pair, and the rest.
    List {
        open: Option<Range<usize>>,
        children: Vec<usize>,
        close: Option<Range<usize>>,
    },
    /// A token, or a node diffed as one (a comment, a string).
    Atom {
        bytes: Range<usize>,
        #[allow(dead_code)] // For the graph search (sd-02).
        kind: AtomKind,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) shape: Shape,
    /// The tree-sitter kind id.
    pub(crate) kind: u16,
    /// Kind, atom text and children's hashes; never positions or
    /// whitespace (a comment's lines are hashed without their indent).
    pub(crate) hash: u64,
    /// How many atoms and delimiters it holds.
    pub(crate) size: u32,
}

/// One side lowered: the nodes, children before their parents, and the root.
#[derive(Debug)]
pub(crate) struct Lowered {
    pub(crate) nodes: Vec<Node>,
    /// A list of the tree's root.
    pub(crate) root: usize,
}

/// Node kinds diffed as one atom, besides those [`atom_kind`] finds by
/// suffix: per language.
const ATOM_KINDS: &[(&str, &str)] = &[
    ("rust", "lifetime"),
    ("javascript", "regex"),
    ("typescript", "regex"),
    ("tsx", "regex"),
];

/// Kind-name endings of nodes diffed as one atom, children and all.
const ATOM_SUFFIXES: &[(&str, AtomKind)] = &[
    ("comment", AtomKind::Comment),
    ("string", AtomKind::String),
    ("string_literal", AtomKind::String),
    ("char_literal", AtomKind::String),
    ("raw_string_literal", AtomKind::String),
    ("heredoc_body", AtomKind::String),
];

/// Pairs of brackets that make a list's first and last children its
/// delimiters.
const BRACKETS: &[(&str, &str)] = &[("(", ")"), ("[", "]"), ("{", "}"), ("<", ">")];

/// Whether `node` is diffed as one atom although it has children, and as
/// what.
fn atom_kind(language: &str, node: TsNode<'_>) -> Option<AtomKind> {
    let kind = node.kind();
    if let Some((_, atom)) = ATOM_SUFFIXES
        .iter()
        .find(|(suffix, _)| kind.ends_with(suffix))
    {
        return Some(*atom);
    }
    ATOM_KINDS
        .iter()
        .any(|&(lang, atom)| lang == language && atom == kind)
        .then_some(AtomKind::Normal)
}

/// `range` without the whitespace at either end.
fn trim(text: &str, range: Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    let start = range.start + (slice.len() - slice.trim_start().len());
    let end = range.start + slice.trim_end().len();
    start..end.max(start)
}

/// A list being built: its tree-sitter node and its lowered children, each
/// with whether it was an anonymous token (a delimiter candidate).
struct Frame {
    kind: u16,
    children: Vec<(usize, bool)>,
}

struct Lowering<'a> {
    language: &'static str,
    text: &'a str,
    nodes: Vec<Node>,
    error_bytes: usize,
}

impl Lowering<'_> {
    /// An atom of `bytes`, `raw` being the node's bytes before trimming.
    fn atom(
        &mut self,
        ts_kind: &str,
        kind_id: u16,
        bytes: Range<usize>,
        raw: Range<usize>,
        kind: AtomKind,
    ) -> usize {
        let mut hasher = DefaultHasher::new();
        0u8.hash(&mut hasher);
        ts_kind.hash(&mut hasher);
        kind.hash(&mut hasher);
        if kind == AtomKind::Comment {
            self.hash_comment(bytes.start, raw.end, &mut hasher);
        } else {
            self.text[bytes.clone()].hash(&mut hasher);
        }
        self.nodes.push(Node {
            shape: Shape::Atom { bytes, kind },
            kind: kind_id,
            hash: hasher.finish(),
            size: 1,
        });
        self.nodes.len() - 1
    }

    /// Hashes a comment's text, `start..end`, so that moving the whole
    /// comment to another indent doesn't change the hash and any other
    /// whitespace change does. Only a final line break is left out (trailing
    /// spaces are kept: Markdown in a doc comment gives them meaning).
    ///
    /// When every later line is empty or starts with the indent of the
    /// comment's first line, that indent is taken off each, which is what
    /// moving the comment whole changes; else the text is hashed as it is.
    /// Which of the two, and which lines were empty, is hashed too, so the
    /// normalized form never equals another comment's unless the two differ
    /// by such a move alone.
    fn hash_comment(&self, start: usize, end: usize, hasher: &mut DefaultHasher) {
        let text = self.text[start..end].trim_end_matches(['\n', '\r']);
        let line_start = self.text[..start].rfind('\n').map_or(0, |at| at + 1);
        let line = &self.text[line_start..];
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let indent = &indent[..indent.len().min(start - line_start)];
        let mut lines = text.split('\n');
        let first = lines.next().unwrap_or_default();
        let moved = lines
            .clone()
            .all(|line| line.is_empty() || line.starts_with(indent));
        moved.hash(hasher);
        first.hash(hasher);
        for line in lines {
            if !moved {
                line.hash(hasher);
            } else if line.is_empty() {
                0u8.hash(hasher);
            } else {
                1u8.hash(hasher);
                line[indent.len()..].hash(hasher);
            }
        }
    }

    /// Lowers `node` if it's an atom (or nothing): `None` for a list.
    fn leaf(&mut self, node: TsNode<'_>) -> Option<Option<usize>> {
        let kind = if node.is_missing() {
            return Some(None);
        } else if node.is_error() {
            AtomKind::Error
        } else if let Some(kind) = atom_kind(self.language, node) {
            kind
        } else if node.child_count() == 0 {
            AtomKind::Normal
        } else {
            return None;
        };
        let raw = node.byte_range();
        let bytes = trim(self.text, raw.clone());
        if bytes.is_empty() {
            return Some(None);
        }
        if kind == AtomKind::Error {
            self.error_bytes += bytes.len();
        }
        Some(Some(self.atom(
            node.kind(),
            node.kind_id(),
            bytes,
            raw,
            kind,
        )))
    }

    fn list(&mut self, frame: Frame) -> usize {
        let Frame { kind, mut children } = frame;
        let mut delimiters = None;
        if let [(first, true), .., (last, true)] = children[..] {
            let text = |id: usize| match &self.nodes[id].shape {
                Shape::Atom { bytes, .. } => Some((&self.text[bytes.clone()], bytes.clone())),
                Shape::List { .. } => None,
            };
            if let (Some((open, open_bytes)), Some((close, close_bytes))) =
                (text(first), text(last))
                && BRACKETS.contains(&(open, close))
            {
                delimiters = Some((open_bytes, close_bytes));
            }
        }
        let (open, close) = match delimiters {
            Some((open, close)) => {
                children.pop();
                children.remove(0);
                (Some(open), Some(close))
            }
            None => (None, None),
        };
        let mut hasher = DefaultHasher::new();
        1u8.hash(&mut hasher);
        kind.hash(&mut hasher);
        let mut size = 0u32;
        for range in open.iter().chain(&close) {
            self.text[range.clone()].hash(&mut hasher);
            size += 1;
        }
        children.len().hash(&mut hasher);
        let children: Vec<usize> = children.into_iter().map(|(id, _)| id).collect();
        for &child in &children {
            self.nodes[child].hash.hash(&mut hasher);
            size = size.saturating_add(self.nodes[child].size);
        }
        self.nodes.push(Node {
            shape: Shape::List {
                open,
                children,
                close,
            },
            kind,
            hash: hasher.finish(),
            size,
        });
        self.nodes.len() - 1
    }
}

/// How many nodes are lowered between asks of the clock.
const CHECK_EVERY: usize = 1024;

/// Lowers `tree`, the parse of `text` in `language`.
pub(crate) fn lower(
    language: &Language,
    tree: &Tree,
    text: &str,
    limits: &Limits,
    out_of_time: &mut impl FnMut() -> bool,
) -> Result<Lowered, Fallback> {
    let mut lowering = Lowering {
        language: language.name(),
        text,
        nodes: Vec::new(),
        error_bytes: 0,
    };
    // The root list holds the tree's root, so a tree that is one atom is a
    // list all the same.
    let mut stack = vec![Frame {
        kind: u16::MAX,
        children: Vec::new(),
    }];
    let mut cursor = tree.walk();
    // Every node added is checked against the limit; the clock is asked
    // every so many.
    let mut check = |lowering: &Lowering<'_>| {
        let count = lowering.nodes.len();
        if count > limits.max_vertices {
            return Err(Fallback::GraphLimit);
        }
        if count.is_multiple_of(CHECK_EVERY) && out_of_time() {
            return Err(Fallback::OutOfTime);
        }
        Ok(())
    };
    loop {
        let node = cursor.node();
        match lowering.leaf(node) {
            Some(atom) => {
                if let Some(atom) = atom
                    && let Some(top) = stack.last_mut()
                {
                    top.children.push((atom, !node.is_named()));
                }
            }
            None => {
                stack.push(Frame {
                    kind: node.kind_id(),
                    children: Vec::new(),
                });
                if cursor.goto_first_child() {
                    continue;
                }
                // `leaf` said it has children.
                let frame = stack.pop().expect("pushed above");
                let id = lowering.list(frame);
                if let Some(top) = stack.last_mut() {
                    top.children.push((id, false));
                }
            }
        }
        check(&lowering)?;
        // On to the next sibling, finishing each list left on the way up.
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                let root = lowering.list(stack.pop().expect("the root list"));
                check(&lowering)?;
                return finish(lowering, root, limits);
            }
            let frame = stack.pop().expect("a frame per list entered");
            let id = lowering.list(frame);
            check(&lowering)?;
            if let Some(top) = stack.last_mut() {
                top.children.push((id, false));
            }
        }
    }
}

fn finish(lowering: Lowering<'_>, root: usize, limits: &Limits) -> Result<Lowered, Fallback> {
    let len = lowering.text.len();
    if len > 0 && lowering.error_bytes as f64 > f64::from(limits.max_error_share) * len as f64 {
        return Err(Fallback::TooManyErrors);
    }
    Ok(Lowered {
        nodes: lowering.nodes,
        root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lowered(text: &str) -> Lowered {
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let tree = fe_syntax::parse_str(rust, text, || false).unwrap();
        lower(rust, &tree, text, &Limits::default(), &mut || false).unwrap()
    }

    fn atoms(lowered: &Lowered, text: &str) -> Vec<String> {
        lowered
            .nodes
            .iter()
            .filter_map(|node| match &node.shape {
                Shape::Atom { bytes, .. } => Some(text[bytes.clone()].to_owned()),
                Shape::List { .. } => None,
            })
            .collect()
    }

    #[test]
    fn brackets_are_delimiters_and_strings_and_comments_are_atoms() {
        let text = "fn f() { g(\"a b\", 'c'); // note\n}";
        let lowered = lowered(text);
        assert_eq!(
            atoms(&lowered, text),
            [
                "fn", "f", "(", ")", "{", "g", "(", "\"a b\"", ",", "'c'", ")", ";", "// note", "}"
            ]
        );
        let delimited = lowered
            .nodes
            .iter()
            .filter_map(|node| match &node.shape {
                Shape::List {
                    open: Some(open),
                    close: Some(close),
                    ..
                } => Some((&text[open.clone()], &text[close.clone()])),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(delimited, [("(", ")"), ("(", ")"), ("{", "}")]);
    }

    #[test]
    fn whitespace_doesnt_change_the_hash_but_text_does() {
        let a = "fn f() { g(a, b); }";
        let b = "fn f()\n{\n    g(\n        a,\n        b,\n    );\n}";
        let c = "fn f() { g(a, c); }";
        let hash = root_hash;
        // `b` has a trailing comma.
        assert_ne!(hash(a), hash(b));
        assert_eq!(hash(a), hash(&b.replace("b,\n", "b\n")));
        assert_ne!(hash(a), hash(c));
    }

    #[test]
    fn graph_limit_counts_nodes() {
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let text = "fn f() { g(a, b); }";
        let tree = fe_syntax::parse_str(rust, text, || false).unwrap();
        let limits = Limits {
            max_vertices: 5,
            ..Limits::default()
        };
        assert_eq!(
            lower(rust, &tree, text, &limits, &mut || false).unwrap_err(),
            Fallback::GraphLimit
        );
        // T880 F3: crossed only by the lists finished on the way up, the
        // root list last of all.
        let all = lowered(text).nodes.len();
        let limits = Limits {
            max_vertices: all - 1,
            ..Limits::default()
        };
        assert_eq!(
            lower(rust, &tree, text, &limits, &mut || false).unwrap_err(),
            Fallback::GraphLimit
        );
        let limits = Limits {
            max_vertices: all,
            ..Limits::default()
        };
        assert!(lower(rust, &tree, text, &limits, &mut || false).is_ok());
    }

    fn root_hash(text: &str) -> u64 {
        let lowered = lowered(text);
        lowered.nodes[lowered.root].hash
    }

    #[test]
    fn a_comment_moved_whole_keeps_its_hash_but_a_whitespace_edit_inside_doesnt() {
        // T880 F1.
        let block = "fn f() {\n    /* a\n       b\n    */\n    g();\n}\n";
        let moved = "fn f() {\n        /* a\n           b\n        */\n        g();\n}\n";
        assert_eq!(root_hash(block), root_hash(moved));
        let inner = "fn f() {\n    /* a\n         b\n    */\n    g();\n}\n";
        assert_ne!(root_hash(block), root_hash(inner));
        // T880 review 2 F1: a later line that loses the whole first-line
        // indent isn't a move (nor equal to keeping it).
        let lost = "fn f() {\n    /* a\n   b\n    */\n    g();\n}\n";
        let kept = "fn f() {\n    /* a\n    \n    b\n    */\n    g();\n}\n";
        let flush = "fn f() {\n    /* a\n\n    b\n    */\n    g();\n}\n";
        let unindented = "fn f() {\n    /* a\nb\n    */\n    g();\n}\n";
        let indented = "fn f() {\n    /* a\n    b\n    */\n    g();\n}\n";
        let hashes = [block, inner, lost, kept, flush, unindented, indented].map(root_hash);
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] {
                assert_ne!(a, b, "{i}");
            }
        }
        // The same comment moved whole, blank lines and all, still matches.
        let flush_moved = "fn f() {\n  /* a\n\n  b\n  */\n    g();\n}\n";
        assert_eq!(root_hash(flush), root_hash(flush_moved));
        // Markdown's hard break: trailing spaces in a doc comment.
        let doc = "/// line one  \n/// line two\nfn f() {}\n";
        let plain = "/// line one\n/// line two\nfn f() {}\n";
        assert_ne!(root_hash(doc), root_hash(plain));
        // Indented code in a doc comment.
        let code = "/// x\n///     code\nfn f() {}\n";
        let less = "/// x\n///   code\nfn f() {}\n";
        assert_ne!(root_hash(code), root_hash(less));
    }
}
