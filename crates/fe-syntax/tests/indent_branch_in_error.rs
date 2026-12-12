//! A branch such as an `else` with no body yet, which the tree may leave in
//! an error with no node around it starting at its `if`'s row: the
//! `@_indent.follows_opener` and `@_indent.opener` captures name that row.
//!
//! The Verse tests are ignored: they load Verse's WebAssembly grammar, which
//! only `scripts/build-grammar-wasm.sh verse` builds. Run them with
//! `cargo test -p fe-syntax --test indent_branch_in_error -- --ignored`. The
//! JSON fixture, with a query where `true` opens and `null` follows, covers
//! the captures without it.

use std::sync::OnceLock;

use fe_buffer::Buffer;
#[cfg(feature = "json")]
use fe_syntax::{GrammarSpec, register_language, suggest_indent};
use fe_syntax::{IndentSuggestion, Language, Syntax, closer_outdents};
#[cfg(feature = "json")]
use std::path::PathBuf;

#[path = "support/extension_module.rs"]
mod extension_module;
#[path = "support/new_row.rs"]
mod new_row;

fn verse() -> &'static Language {
    static VERSE: OnceLock<&'static Language> = OnceLock::new();
    VERSE.get_or_init(|| extension_module::load("verse", "tree-sitter-verse.wasm"))
}

fn indent_of(text: &str, row: u32) -> usize {
    let line = text.split('\n').nth(row as usize).unwrap();
    line.len() - line.trim_start().len()
}

/// The columns Enter after `row` of `text` gives, in four-space levels.
#[track_caller]
fn column_after(language: &'static Language, text: &str, row: u32) -> usize {
    match new_row::after(language, text, row) {
        Some(IndentSuggestion::Relative { basis_row, delta }) => {
            assert!(basis_row <= row, "basis {basis_row} of {text:?}");
            (indent_of(text, basis_row) as i32 + 4 * delta) as usize
        }
        other => panic!("{other:?} after row {row} of {text:?}"),
    }
}

/// The column the last row of `text` is at once lined up as a closer.
fn lined_up(language: &'static Language, text: &str) -> usize {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language, &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    let row = buffer.text().row_count() - 1;
    let basis = closer_outdents(&syntax, buffer.text(), row);
    indent_of(text, basis.unwrap_or(row))
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn enter_after_a_nested_branch_with_no_body_goes_a_level_past_its_if() {
    // The text before the branch, and the inner `if`'s column.
    for (head, column) in [
        ("if (O):\n    if (A):\n        1", 4),
        ("F():void =\n    if (A):\n        1", 4),
        ("F():void =\n    if (O):\n        if (A):\n            1", 8),
        ("if (O):\n    X := 1\n    Y := if (A):\n        1", 4),
    ] {
        for keyword in ["else", "else:", "else if (B):", "else: # c"] {
            // Typed in the body, where Enter left the caret, or beside it.
            for typed in [column + 4, column] {
                let text = format!("{head}\n{}{keyword}", " ".repeat(typed));
                let row = text.split('\n').count() as u32 - 1;
                assert_eq!(column_after(verse(), &text, row), column + 4, "{text}");
                assert_eq!(lined_up(verse(), &text), column, "{text}");
            }
        }
    }
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh verse"]
fn a_comment_is_never_an_intervening_if() {
    let comments = [
        // Ending the body.
        "    <#>\n        if x",
        "    <#> if (B):\n        if (C):",
        // Between the body and the `else`, at the `if`'s column and deeper.
        "# if (B):",
        "    # if (B):",
        "<# if (B): #>",
        "    <#\n    if (B):\n    #>",
    ];
    // Top level and nested.
    for (outer, column) in [("", 0), ("F():void =\n", 4), ("if (O):\n", 4)] {
        let pad = " ".repeat(column);
        for comment in comments {
            let comment = comment.replace('\n', &format!("\n{pad}"));
            for keyword in ["else", "else:", "else if (D):"] {
                for typed in [column + 4, column] {
                    let text = format!(
                        "{outer}{pad}if (A):\n{pad}    1\n{pad}{comment}\n{}{keyword}",
                        " ".repeat(typed)
                    );
                    assert_eq!(lined_up(verse(), &text), column, "{text}");
                    let row = text.split('\n').count() as u32 - 1;
                    if keyword != "else" {
                        assert_eq!(column_after(verse(), &text, row), column + 4, "{text}");
                    }
                    // And with the branch's body already there.
                    let body = format!("{text}\n{pad}        2");
                    let buffer = Buffer::new(&body);
                    let mut syntax = Syntax::new(verse(), &buffer.snapshot());
                    syntax.finish(syntax.parse_job().run());
                    let basis = closer_outdents(&syntax, buffer.text(), row);
                    let got = indent_of(&body, basis.unwrap_or(row));
                    assert_eq!(got, column, "{body}");
                }
            }
        }
    }
}

/// The JSON fixture, `true` opening and `null` following.
#[cfg(feature = "json")]
fn json() -> &'static Language {
    static JSON: OnceLock<&'static Language> = OnceLock::new();
    JSON.get_or_init(|| {
        let indents: PathBuf =
            std::env::temp_dir().join(format!("branch-in-error-{}.scm", std::process::id()));
        std::fs::write(
            &indents,
            "(null) @_indent.follows_opener
             (true) @_indent.opener",
        )
        .unwrap();
        // Read at run time: a path compiled in can name a deleted snapshot.
        let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo"));
        let language = register_language(&GrammarSpec {
            language: "branch_json".into(),
            wasm: manifest.join("tests/fixtures/tree-sitter-json.wasm"),
            indents: Some(indents.clone()),
            ..GrammarSpec::default()
        })
        .unwrap();
        std::fs::remove_file(indents).unwrap();
        language
    })
}

#[test]
#[cfg(feature = "json")]
fn a_following_node_lines_up_with_the_opener_indented_no_more_than_it() {
    for (text, column) in [
        ("[\n    true\n        1\n        null", 4),
        // The deeper opener is past the branch's column.
        ("[\n    true\n        true\n    null", 4),
        ("[\n    true\n        true\n        null", 8),
    ] {
        assert_eq!(lined_up(json(), text), column, "{text}");
        let row = text.split('\n').count() as u32 - 1;
        assert_eq!(column_after(json(), text, row), column + 4, "{text}");
    }
    // No opener: left where it is.
    let text = "[\n        1\n    null";
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(json(), &buffer.snapshot());
    syntax.finish(syntax.parse_job().run());
    assert_eq!(closer_outdents(&syntax, buffer.text(), 2), None);
    assert_ne!(
        suggest_indent(&syntax, buffer.text(), 2),
        Some(IndentSuggestion::Zero)
    );
}
