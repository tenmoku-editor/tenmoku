//! A registered grammar's indents query ([`GrammarSpec::indents`]):
//! [`suggest_indent`] and [`closer_outdents`] read it as they read a
//! built-in's, one registered without a query still suggests nothing, and a
//! query that doesn't compile, or has a capture or predicate `indent.rs`
//! doesn't know, leaves the language registered without indents, reported
//! rather than a panic. The JSON fixture, given the built-in JSON indents
//! query as an extension would give its own, stands in for every grammar.

#![cfg(feature = "json")]

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use fe_buffer::Buffer;
use fe_syntax::{
    GrammarError, GrammarSpec, IndentSuggestion, Language, Syntax, closer_outdents,
    language_by_name, register_language, register_language_reporting, suggest_indent,
};
use tree_sitter::QueryErrorKind;

/// The built-in JSON indents query, given as an extension's file.
const JSON_INDENTS: &str = "queries/indents/json.scm";

/// `path` in this crate.
fn crate_file(path: &str) -> PathBuf {
    // Read at run time: a path compiled in can name a deleted snapshot.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    Path::new(&manifest).join(path)
}

/// The JSON fixture as `language`, with the indents query at `indents` in
/// this crate.
fn spec(language: &str, indents: Option<&str>) -> GrammarSpec {
    GrammarSpec {
        language: language.into(),
        wasm: crate_file("tests/fixtures/tree-sitter-json.wasm"),
        indents: indents.map(crate_file),
        ..GrammarSpec::default()
    }
}

/// Over several rows, with brackets, a comment the query captures and a
/// closer at a row's start.
const SAMPLE: &str = "{
  \"a\": [
    1,
    2
  ],
  /* note
     more */
  \"b\": {}
}";

/// Each row's suggestion and closer row in `text` for `language`.
fn indents(
    language: &'static Language,
    text: &str,
) -> Vec<(Option<IndentSuggestion>, Option<u32>)> {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language, &buffer.snapshot());
    assert!(syntax.parse_within(Duration::from_secs(10)));
    (0..buffer.text().row_count())
        .map(|row| {
            (
                suggest_indent(&syntax, buffer.text(), row),
                closer_outdents(&syntax, buffer.text(), row),
            )
        })
        .collect()
}

fn none(text: &str) -> Vec<(Option<IndentSuggestion>, Option<u32>)> {
    vec![(None, None); text.lines().count()]
}

#[test]
fn a_registered_query_indents_as_the_built_in_does() {
    let language = register_language(&spec("ind_json", Some(JSON_INDENTS))).unwrap();
    let registered = indents(language, SAMPLE);
    assert_eq!(
        registered,
        indents(language_by_name("json").unwrap(), SAMPLE)
    );

    let relative = |basis_row, delta| Some(IndentSuggestion::Relative { basis_row, delta });
    // A bracket's rows are a level in, and its closer lines up with its
    // opener's row.
    assert_eq!(registered[2], (relative(1, 1), None));
    assert_eq!(registered[4].1, Some(1));
    // The query's own `@indent.ignore` keeps the comment's row as the row
    // before has it.
    assert_eq!(registered[6].0, relative(5, 0));
}

#[test]
fn a_language_without_a_query_suggests_nothing() {
    let language = register_language(&spec("ind_none", None)).unwrap();
    assert_eq!(indents(language, SAMPLE), none(SAMPLE));
}

/// An indents query that doesn't load: its file, the error's kind, and for
/// a capture or predicate we don't know, its row and name.
type BadQuery = (&'static str, QueryErrorKind, Option<(usize, &'static str)>);

const BAD_QUERIES: [BadQuery; 5] = [
    (
        "tests/fixtures/indents-bad-syntax.scm",
        QueryErrorKind::Syntax,
        None,
    ),
    (
        "tests/fixtures/indents-bad-capture.scm",
        QueryErrorKind::Capture,
        Some((4, "indent.align")),
    ),
    (
        "tests/fixtures/indents-bad-predicate.scm",
        QueryErrorKind::Predicate,
        Some((3, "is-shallow?")),
    ),
    (
        "tests/fixtures/indents-bad-is.scm",
        QueryErrorKind::Predicate,
        Some((3, "is?")),
    ),
    (
        "tests/fixtures/indents-bad-is-not.scm",
        QueryErrorKind::Predicate,
        Some((3, "is-not?")),
    ),
];

/// Registers `name` with each of [`BAD_QUERIES`]: it's registered, without
/// indents, and the error is reported, not a panic.
fn bad_queries_leave_no_indents(name: &str) {
    for (file, kind, at) in BAD_QUERIES {
        let mut errors = Vec::new();
        let language =
            register_language_reporting(&spec(name, Some(file)), |error| errors.push(error))
                .unwrap_or_else(|error| panic!("{file}: {error}"));
        let [
            GrammarError::Query {
                file: at_fault,
                error,
            },
        ] = &errors[..]
        else {
            panic!("{file}: one query error, not {errors:?}");
        };
        assert_eq!(*at_fault, crate_file(file));
        assert_eq!(error.kind, kind, "{file}: {error}");
        if let Some((row, message)) = at {
            assert_eq!((error.row, &*error.message), (row, message), "{file}");
        }
        assert!(std::ptr::eq(language_by_name(name).unwrap(), language));
        assert_eq!(indents(language, SAMPLE), none(SAMPLE), "{file}");

        // Without a caller to report to, it's logged, not a panic.
        register_language(&spec(name, Some(file))).unwrap();
    }
}

#[test]
fn a_bad_query_registers_the_language_without_indents() {
    bad_queries_leave_no_indents("ind_bad");
}

/// A registered language named as a built-in this build leaves out, as the
/// C++ extension registers `cpp` without the `cpp` feature, gets its own
/// query or none, never the built-in's.
#[cfg(not(feature = "cpp"))]
#[test]
fn a_registered_name_with_a_built_in_query_uses_its_own() {
    let json = indents(language_by_name("json").unwrap(), SAMPLE);
    let language = register_language(&spec("cpp", None)).unwrap();
    assert_eq!(indents(language, SAMPLE), none(SAMPLE));
    register_language(&spec("cpp", Some(JSON_INDENTS))).unwrap();
    assert_eq!(indents(language, SAMPLE), json);
    bad_queries_leave_no_indents("cpp");
}

#[test]
fn registering_again_replaces_the_query() {
    let language = register_language(&spec("ind_again", None)).unwrap();
    assert_eq!(indents(language, SAMPLE), none(SAMPLE));

    // The grammar's files are unchanged, so the language is kept, and its
    // trees get the query now given.
    let again = register_language(&spec("ind_again", Some(JSON_INDENTS))).unwrap();
    assert!(std::ptr::eq(again, language));
    assert_ne!(indents(language, SAMPLE), none(SAMPLE));

    let mut errors = Vec::new();
    let spec = spec("ind_again", Some("tests/fixtures/indents-bad-capture.scm"));
    register_language_reporting(&spec, |error| errors.push(error)).unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(indents(language, SAMPLE), none(SAMPLE));
}
