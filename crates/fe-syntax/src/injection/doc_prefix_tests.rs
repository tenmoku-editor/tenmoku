//! `injection.doc-prefix`: a run of doc comment lines, one host node each, is
//! one layer, with each line's prefix left out.

use std::{collections::HashSet, ops::Range, time::Instant};

use fe_buffer::Buffer;

use super::{Collected, DocRun, InjectionQuery, RUN_SIBLINGS};
use crate::*;

fn parsed(name: &str, text: &str) -> (Buffer, Syntax) {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language_by_name(name).unwrap(), buffer.current());
    syntax.finish(syntax.parse_job().run_until(|_| || false));
    (buffer, syntax)
}

/// The text of each xml layer kept after highlighting `range` of `text`.
fn layers(text: &str, range: Range<usize>) -> Vec<Vec<&str>> {
    language_by_name("xml");
    let (_buffer, syntax) = parsed("csharp", text);
    syntax.highlights_compiling(range);
    syntax
        .layers()
        .into_iter()
        .filter(|(language, _)| *language == "xml")
        .map(|(_, ranges)| ranges.into_iter().map(|range| &text[range]).collect())
        .collect()
}

#[test]
fn a_run_of_doc_lines_is_one_layer_without_its_prefixes() {
    let text =
        "class C\n{\n    /// <summary>\n    /// Text\n    /// </summary>\n    void F() { }\n}\n";
    assert_eq!(
        layers(text, 0..text.len()),
        [[" <summary>\n", " Text\n", " </summary>"]]
    );
}

#[test]
fn a_blank_row_or_another_node_ends_a_run() {
    let text = "class C\n{\n    /// <a/>\n\n    /// <b/>\n    // plain\n    /// <c/>\n    void F() { }\n    /// <d/>\n    void G() { }\n}\n";
    assert_eq!(
        layers(text, 0..text.len()),
        [[" <a/>"], [" <b/>"], [" <c/>"], [" <d/>"]]
    );
}

#[test]
fn lines_with_the_prefix_and_more_of_its_last_byte_are_not_doc_lines() {
    let text = "/// <a>\n//// <b/>\n/// </a>\nclass C { }\n";
    assert_eq!(layers(text, 0..text.len()), [[" <a>"], [" </a>"]]);
    // Nor a plain comment, nor an empty `///` line's nothing.
    let text = "// <a/>\n/* <b/> */\n///\n/// <c/>\nclass C { }\n";
    assert_eq!(layers(text, 0..text.len()), [["\n", " <c/>"]]);
}

/// Highlighting only a run's last line still parses the whole run, so its
/// closing tag pairs with the opening one off screen.
#[test]
fn highlighting_part_of_a_run_takes_all_of_it() {
    let text = "/// <summary>\n/// Text\n/// </summary>\nclass C { }\n";
    let last = text.find("/// </summary>").unwrap();
    assert_eq!(
        layers(text, last..last + 5),
        [[" <summary>\n", " Text\n", " </summary>"]]
    );
}

/// The break between two lines is the layer's, with any blanks before it, but
/// not the indentation or the prefix after it.
#[test]
fn a_run_keeps_the_breaks_between_its_lines() {
    let text = "class C\n{\n\t///<a \n\t///b=\"c\"/>\n}\n";
    assert_eq!(layers(text, 0..text.len()), [["<a \n", "b=\"c\"/>"]]);
}

/// An empty prefix is no prefix: the pattern injects as one without it.
#[test]
fn an_empty_doc_prefix_is_ignored() {
    let grammar: tree_sitter::Language = tree_sitter_c_sharp::LANGUAGE.into();
    let source = "((comment) @injection.content (#set! injection.language \"xml\") (#set! injection.doc-prefix \"\"))\n\
                  ((comment) @injection.content (#set! injection.language \"xml\") (#set! injection.doc-prefix \"///\"))";
    let query = InjectionQuery::new(&grammar, source).unwrap();
    assert_eq!(query.doc_prefixes, [None, Some("///".into())]);
}

/// Walking a parent's children for a run checks the deadline at each.
#[test]
fn collecting_a_run_stops_at_the_deadline() {
    let text = format!("{}class C {{ }}\n", "/// <a/>\n".repeat(200));
    let (buffer, syntax) = parsed("csharp", &text);
    let tree = syntax.tree().unwrap();
    let last = tree
        .root_node()
        .descendant_for_byte_range(text.len() - 20, text.len() - 19)
        .filter(|node| node.kind() == "comment")
        .expect("the last doc line");
    let run = |deadline| {
        let run = DocRun {
            text: buffer.text(),
            prefix: b"///",
            pattern_ix: 0,
            include_children: false,
            deadline,
        };
        let (mut combined, mut ranges) = (HashSet::new(), Vec::new());
        let collected = run.add(last, &mut combined, &mut ranges);
        (collected, combined.len(), ranges.len())
    };
    assert_eq!(run(None), (Collected::All, 200, 200));
    assert_eq!(run(Some(Instant::now())).0, Collected::OutOfTime);
}

/// The run holding the `ix`th doc line of `text`, as its lines' count, and
/// how many children were visited to find it.
fn run_of(text: &str, ix: usize) -> (usize, usize) {
    let (buffer, syntax) = parsed("csharp", text);
    let (at, _) = text.match_indices("///").nth(ix).expect("a doc line");
    let node = syntax
        .tree()
        .unwrap()
        .root_node()
        .descendant_for_byte_range(at, at + 1)
        .filter(|node| node.kind() == "comment")
        .expect("a comment");
    let run = DocRun {
        text: buffer.text(),
        prefix: b"///",
        pattern_ix: 0,
        include_children: false,
        deadline: None,
    };
    let (mut combined, mut ranges) = (HashSet::new(), Vec::new());
    RUN_SIBLINGS.set(0);
    assert_eq!(run.add(node, &mut combined, &mut ranges), Collected::All);
    (combined.len(), RUN_SIBLINGS.get())
}

/// Whichever line of a run is matched, all of it is found: lines before it,
/// back to a member, a blank row or the parent's start, and lines after.
#[test]
fn a_run_is_found_from_any_of_its_lines() {
    let lines = "/// <a/>\n".repeat(40);
    for before in ["", "class B { }\n", "/// <b/>\n\n", "// plain\n"] {
        let text = format!("{before}{lines}class C {{ }}\n");
        let first = before.matches("///").count();
        for ix in [0, 1, 2, 3, 7, 20, 38, 39] {
            assert_eq!(
                run_of(&text, first + ix).0,
                40,
                "line {ix} after {before:?}"
            );
        }
    }
}

/// Finding a run visits no more children for more members before it, and in
/// proportion to its length from its last line.
#[test]
fn run_discovery_does_not_grow_with_preceding_members() {
    let text = |members: usize, lines: usize| {
        let members: String = (0..members)
            .map(|ix| format!("    /// <m/>\n    int f{ix};\n    // plain\n"))
            .collect();
        let doc = "    /// <a/>\n".repeat(lines);
        format!("class C\n{{\n{members}{doc}    void F() {{ }}\n}}\n")
    };
    for ix in [0, 2] {
        let (few, many) = (
            run_of(&text(1, 3), 1 + ix),
            run_of(&text(2000, 3), 2000 + ix),
        );
        assert_eq!(few.0, 3);
        assert_eq!(many, few, "line {ix}");
        assert!(many.1 < 20, "line {ix}: {many:?}");
    }
    for lines in [10, 100, 1000] {
        let (found, visited) = run_of(&text(2000, lines), 2000 + lines - 1);
        assert_eq!(found, lines);
        assert!(visited < 5 * lines + 20, "{lines} lines: {visited}");
    }
}
