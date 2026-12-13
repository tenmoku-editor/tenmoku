//! A sample's problems, found with its language's real driver: the parse a
//! [`Syntax`] runs, and its highlights with every injected language loaded.

use std::collections::BTreeSet;

use fe_buffer::Buffer;
use fe_syntax::{Language, Syntax};
use tree_sitter::Node;

use crate::{Problem, ProblemKind};

/// How many times the highlights are taken again for languages their
/// injections still lacked: each round loads those it found.
const ROUNDS: usize = 8;

/// `text`'s problems as `language`: an ERROR or MISSING node, or no
/// highlights at all.
pub(crate) fn check(language: &'static Language, text: &str) -> Vec<Problem> {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language, buffer.current());
    syntax.finish(syntax.parse_job().run());
    let Some(tree) = syntax.tree() else {
        return vec![Problem::new(
            ProblemKind::ParseError,
            "no tree: the parse stopped",
        )];
    };
    let mut problems = Vec::new();
    if let Some(node) = first_error(tree.root_node()) {
        let at = node.start_position();
        let what = match node.is_missing() {
            true => format!("MISSING {}", node.kind()),
            false => "ERROR".to_owned(),
        };
        problems.push(Problem::new(
            ProblemKind::ParseError,
            format!("{what} at {}:{}", at.row + 1, at.column + 1),
        ));
    }
    let mut spans = Vec::new();
    for _ in 0..ROUNDS {
        spans = syntax.highlights(0..text.len());
        let missing = syntax.take_missing_languages();
        if missing.is_empty() {
            break;
        }
        for name in missing {
            fe_syntax::language_by_name(name);
        }
    }
    if spans.is_empty() {
        problems.push(Problem::new(
            ProblemKind::NoHighlights,
            "no span is highlighted",
        ));
    }
    problems
}

/// The languages the fences of the Markdown `text` name, as written but for
/// what follows a comma or colon.
pub(crate) fn fence_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(markdown) = fe_syntax::language_by_name("markdown") else {
        return names;
    };
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(markdown, buffer.current());
    syntax.finish(syntax.parse_job().run());
    let Some(tree) = syntax.tree() else {
        return names;
    };
    let mut nodes = vec![tree.root_node()];
    while let Some(node) = nodes.pop() {
        if node.kind() == "language" {
            let name = text.get(node.byte_range()).unwrap_or_default();
            let name = name.split([',', ':']).next().unwrap_or_default().trim();
            names.insert(name.to_owned());
        }
        let mut cursor = node.walk();
        nodes.extend(node.children(&mut cursor));
    }
    names
}

/// The first ERROR or MISSING node under `node`, in document order.
fn first_error(node: Node<'_>) -> Option<Node<'_>> {
    if node.is_error() || node.is_missing() {
        return Some(node);
    }
    if !node.has_error() {
        return None;
    }
    let mut cursor = node.walk();
    let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
    children.into_iter().find_map(first_error)
}
