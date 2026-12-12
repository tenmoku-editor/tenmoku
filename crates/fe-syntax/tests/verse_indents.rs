//! Indent on Enter in Verse, from `extensions/grammars/verse/indents.scm`.
//!
//! Ignored: they load Verse's WebAssembly grammar, which only
//! `scripts/build-grammar-wasm.sh verse` builds. Run them with
//! `cargo test -p fe-syntax --test verse_indents -- --ignored`.

use std::sync::OnceLock;

use fe_buffer::Buffer;
use fe_syntax::{
    IndentSuggestion::{self, Relative},
    Language, Syntax, closer_outdents, suggest_indent,
};

#[path = "support/extension_module.rs"]
mod extension_module;
#[path = "support/new_row.rs"]
mod new_row;

fn verse() -> &'static Language {
    static VERSE: OnceLock<&'static Language> = OnceLock::new();
    VERSE.get_or_init(|| extension_module::load("verse", "tree-sitter-verse.wasm"))
}

/// The row each opener of an indented block ends.
const HEADERS: [&str; 11] = [
    "F()<suspends>:void =",
    "if (X := Arr[0]):",
    "for (I := 0..9):",
    "loop:",
    "block:",
    "race:",
    "sync:",
    "spawn:",
    "Thing := class(parent):",
    "Thing :=",
    "case (Phase):",
];

fn rel(basis_row: u32, delta: i32) -> Option<IndentSuggestion> {
    Some(Relative { basis_row, delta })
}

/// The columns Enter after `row` of `text` gives, in four-space levels.
#[track_caller]
fn column_after(text: &str, row: u32) -> usize {
    let lines: Vec<&str> = text.split('\n').collect();
    let indent = |row: u32| {
        let line = lines[row as usize];
        (line.len() - line.trim_start().len()) as i32
    };
    match new_row::after(verse(), text, row) {
        Some(Relative { basis_row, delta }) => {
            // A basis past `row` is a row the new one pushed down.
            let basis = if basis_row > row {
                basis_row - 1
            } else {
                basis_row
            };
            (indent(basis) + 4 * delta) as usize
        }
        Some(IndentSuggestion::Zero) => 0,
        None => panic!("no suggestion after row {row} of {text:?}"),
    }
}

/// `row`'s suggestion and the row it lines up with as a closer.
fn at(text: &str, row: u32) -> (Option<IndentSuggestion>, Option<u32>) {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(verse(), &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    (
        suggest_indent(&syntax, buffer.text(), row),
        closer_outdents(&syntax, buffer.text(), row),
    )
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn the_row_after_an_empty_header_is_one_level_in() {
    for header in HEADERS {
        assert_eq!(column_after(header, 0), 4, "{header}");
        // The row Enter makes may already carry copied indentation.
        assert_eq!(at(&format!("{header}\n    "), 1).0, rel(0, 1), "{header}");
        let nested = format!("C := class:\n    {header}");
        assert_eq!(column_after(&nested, 1), 8, "{nested}");
        let followed = format!("{nested}\n\n    Y : int = 0");
        assert_eq!(column_after(&followed, 1), 8, "{followed}");
    }
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn the_rows_of_a_colon_block_keep_its_level() {
    for header in HEADERS {
        let text = format!("{header}\n    A\n    B");
        for row in [0, 1, 2] {
            assert_eq!(column_after(&text, row), 4, "{header} row {row}");
        }
    }
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn a_blank_row_after_a_block_keeps_its_level() {
    let text = "F():void =\n    if (X):\n        A\n    B\n\nG():void =\n    C";
    assert_eq!(column_after(text, 2), 8);
    assert_eq!(column_after(text, 3), 4);
    assert_eq!(column_after(text, 6), 4);
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn a_finished_one_row_statement_does_not_indent_the_next() {
    for text in [
        "A := 1",
        "using { /Verse.org/Simulation }",
        "F():void = X",
        "F():void = { }",
        "block { set S = 0 }",
    ] {
        assert_eq!(column_after(text, 0), 0, "{text}");
    }
    assert_eq!(column_after("F():void =\n    A := 1", 1), 4);
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn braces_and_brackets_indent_and_their_closers_line_up() {
    for (opener, closer) in [
        ("F():void = {", "}"),
        ("if (X) {", "}"),
        ("X := array{", "}"),
        ("G(", ")"),
        ("G[", "]"),
    ] {
        assert_eq!(column_after(opener, 0), 4, "{opener}");
        let closed = format!("{opener}\n    1\n{closer}");
        assert_eq!(column_after(&closed, 0), 4, "{closed}");
        assert_eq!(at(&closed, 2), (rel(0, 0), Some(0)), "{closed}");
        let nested = format!("F():void =\n    {opener}");
        assert_eq!(column_after(&nested, 1), 8, "{nested}");
        let closed = format!("{nested}\n        1\n    {closer}");
        assert_eq!(at(&closed, 3).1, Some(1), "{closed}");
    }
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn else_lines_up_with_its_if() {
    // Already beside the `if`: nothing moves.
    for (text, row, want) in [
        ("if (A):\n    1\nelse:\n    2", 2, rel(0, 0)),
        (
            "if (A):\n    1\nelse if (B):\n    2\nelse:\n    3",
            4,
            rel(0, 0),
        ),
        ("X := if (A):\n    1\nelse:\n    2", 2, rel(0, 0)),
        ("if (A):\n    1\n# c\nelse:\n    2", 3, rel(0, 0)),
        (
            "F():void =\n    if (A):\n        1\n    else:\n        2",
            3,
            rel(0, 1),
        ),
    ] {
        assert_eq!(at(text, row), (want, None), "{text}");
    }
    // Typed inside the `if`'s body: it moves out to the `if`.
    for (text, row, if_row) in [
        ("if (A):\n    1\n    else:\n        2", 2, 0),
        (
            "F():void =\n    if (A):\n        1\n        else:\n            2",
            3,
            1,
        ),
        (
            "F():void =\n    if (A):\n        1\n        else if (B):\n            2",
            3,
            1,
        ),
    ] {
        assert_eq!(at(text, row), (rel(if_row, 0), Some(if_row)), "{text}");
    }
    // Whatever the statement before it mentions, and past comments.
    for body in [
        "Print(\"if\")",
        "X := Find(\"if\")",
        "set X = 1",
        "return X",
        "return",
        "return option{1}",
        "loop:\n        B",
        "1\n    # if",
        "1\n    <# if #>",
    ] {
        let text = format!("if (A):\n    {body}\n    else:\n        2");
        let row = text.split('\n').count() as u32 - 2;
        assert_eq!(at(&text, row).1, Some(0), "{text}");
    }
    // After an `if` of the body's own, it's that one's.
    for inner in [
        "if (B):",
        "X := if (B):",
        "set X = if (B):",
        "return if (B):",
    ] {
        let text = format!("if (A):\n    {inner}\n        1\n    # c\n    else:\n        2");
        // Rows 3 and 4 are the comment and the `else`.
        assert_eq!(at(&text, 4), (rel(0, 1), None), "{text}");
    }
    // A returned `if` is an `if` like any other.
    let text = "F():int =\n    return if (A):\n        1\n        else:\n            2";
    assert_eq!(at(text, 3), (rel(1, 0), Some(1)), "{text}");
    // Before the `else` has a body.
    for keyword in ["else", "else:", "else if (B):"] {
        for body in ["1", "Print(\"if\")", "1\n    # c"] {
            let text = format!("if (A):\n    {body}\n    {keyword}");
            let row = text.split('\n').count() as u32 - 1;
            assert_eq!(at(&text, row), (rel(row - 1, -1), Some(0)), "{text}");
        }
    }
    // `else if` after a returned macro.
    let text = "if (A):\n    return option{1}\n    else if (B):\n        2";
    assert_eq!(at(text, 2), (rel(0, 0), Some(0)), "{text}");
    // An `if` in a string or a comment isn't one.
    for body in [
        "Print(\"if (B):\")",
        "Print(\"a \\\" if: #\")",
        "C := '\"'\n    Print(\"if (B):\")",
        "1 # if (B):",
        "<# if (B):\n    if: #>\n    1",
        "Iffy := if_1 + i + elif",
    ] {
        for keyword in ["else", "else:", "else if (C):"] {
            let text = format!("if (A):\n    {body}\n    {keyword}");
            let row = text.split('\n').count() as u32 - 1;
            assert_eq!(at(&text, row), (rel(row - 1, -1), Some(0)), "{text}");
        }
    }
    // A body that opens another block that isn't an `if`'s.
    for opener in [
        "loop:",
        "block:",
        "defer:",
        "X :=",
        "Thing := class:",
        "for (I := 0..9):",
    ] {
        for keyword in ["else:", "else if (C):"] {
            let text = format!("if (A):\n    {opener}\n        B\n    {keyword}");
            assert_eq!(at(&text, 3), (rel(2, -2), Some(0)), "{text}");
        }
    }
    // One that is: the `else` is that `if`'s.
    for inner in ["if (B):", "X := if (B):", "if:", "if (B): # c"] {
        let text = format!("if (A):\n    {inner}\n        1\n    else:");
        assert_eq!(at(&text, 3).1, None, "{text}");
    }
    // Nested, the flat error starts above the `if`: the `else` lines up with
    // the nearest `if` before it (tests/indent_branch_in_error.rs has more).
    for (text, if_row) in [
        ("F():void =\n    if (A):\n        1\n        else:", 1),
        ("if (O):\n    if (A):\n        1\n        else:", 1),
    ] {
        assert_eq!(at(text, 3), (rel(2, 0), Some(if_row)), "{text}");
    }
    // The body of an `else` is a level in.
    assert_eq!(column_after("if (A):\n    1\nelse:", 2), 4);
    assert_eq!(
        column_after("F():void =\n    if (A):\n        1\n    else if (B):", 3),
        8
    );
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn comment_rows_keep_the_previous_rows_indentation() {
    for (text, row) in [
        ("F():void =\n    <# one\ntwo #>", 2),
        ("F():void =\n    <# one\n    two\n  #>", 3),
        ("F():void =\n    <#>\n        c\n      d\n    E", 3),
    ] {
        assert_eq!(at(text, row).0, rel(row - 1, 0), "{text}");
    }
}
