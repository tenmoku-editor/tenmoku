//! Every language looks designed: in every built-in and first-party grammar
//! golden, two neighbouring tokens of different roles are drawn in different
//! colours in Yohen and Hakuji (T2118). Tenmoku Dark, Light and Ember are
//! reported, not held to it; ports such as Monokai share colours upstream.
//!
//! A golden is one token per line, `<row>:<start>-<end> <capture> "<text>"`
//! with 1-based rows and byte columns (`crates/fe-syntax/src/tests/golden.rs`).
//! Two tokens are neighbours when they follow each other in the golden on
//! one row with only spaces or tabs between them in the sample.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_config::{Color, EditorPalette, themes};
use fe_syntax::{Highlight, resolve_theme};
use kiln_core::theme::ThemeData;

/// Highlights grouped into the design's roles, by the row of the Syntax table
/// in `docs/design/design-system.md` each comes from: `(capture prefix,
/// role, row)`. A capture takes the role of its longest listed prefix.
/// Captures in one role may share a colour; different roles may not when
/// they touch, unless [`ALLOWED`] says why.
const ROLES: &[(&str, &str, &str)] = &[
    ("keyword", "keyword", "Keyword"),
    ("function", "function", "Function"),
    ("function.macro", "lapis", "Macro, attribute"),
    ("type", "type", "Type"),
    // Constructors and modules name types and namespaces: Seiji, as types.
    ("constructor", "type", "Type"),
    ("module", "type", "Type"),
    ("tag", "tag", "Tag"),
    ("string", "string", "String"),
    // A symbol or atom (`:ok`, Elixir's `name:`, Lisp's `:key`) names a
    // value, as a data file's key does.
    ("string.special", "lapis", "Key"),
    ("string.special.key", "lapis", "Key"),
    ("number", "constant", "Number, constant"),
    // An escape (`\n`, LaTeX's `\$`, a Lisp format's `~,`) is a character
    // constant, and a format placeholder (`%5.1f`, `{0!r}`) stands for a
    // value: the string's special parts, Peach bloom.
    ("escape", "constant", "Number, constant"),
    ("string.placeholder", "constant", "Number, constant"),
    ("constant", "constant", "Number, constant"),
    ("attribute", "lapis", "Macro, attribute"),
    ("property", "lapis", "Property"),
    // A label (`'outer:`, `goto end`) names a place, as a key names a value.
    ("label", "lapis", "Key"),
    // Builtins (`self`, `this`, `window`) too.
    ("variable", "variable", "Variable"),
    // Code in another language, uncoloured: the editor's ink.
    ("embedded", "variable", "Variable"),
    ("comment", "comment", "Comment"),
    ("operator", "operator", "Operator"),
    ("punctuation", "punctuation", "Punctuation"),
    // Prose in Markdown and doc comments: not a row of the table.
    ("markup", "markup", "(none: prose)"),
];

/// Neighbouring captures of different roles that may share a colour:
/// `(theme, capture a, capture b, golden, why)`. Captures match by prefix
/// in either order; an empty theme or golden matches any. Each entry says
/// why the design means the pair to share, or names the card that fixes it.
const ALLOWED: &[(&str, &str, &str, &str, &str)] = &[
    (
        "",
        "punctuation.special",
        "keyword",
        "",
        "template and interpolation delimiters (`{{`, `${`, `<?php`) wear the keyword \
         glaze, as the keywords inside them do (T2114)",
    ),
    (
        "",
        "operator",
        "punctuation",
        "",
        "operators are Iron with punctuation (the Syntax table's Operator row): the \
         code's quiet scaffolding, so the names and values between them carry the colour",
    ),
    (
        "",
        "markup.raw",
        "string",
        "",
        "T2461: a fenced or raw block's injected code keeps the block's raw capture (Oribe) \
         over its uncaptured gaps, so the brackets around a string take the string's colour",
    ),
];

/// The themes audited: `(id, whether a finding fails the test)`.
const THEMES: &[(&str, bool)] = &[
    ("yohen", true),
    ("hakuji", true),
    ("tenmoku-dark", false),
    ("tenmoku-light", false),
    ("tenmoku-ember", false),
];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every grammar golden, repository-relative: the built-ins' in
/// `crates/fe-syntax/tests/golden` and the first-party wasm grammars' in
/// `extensions/grammars/*/test`.
fn goldens() -> Vec<String> {
    let root = repository();
    let mut dirs = vec!["crates/fe-syntax/tests/golden".to_owned()];
    for entry in fs::read_dir(root.join("extensions/grammars")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        dirs.push(format!("extensions/grammars/{name}/test"));
    }
    let mut goldens = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(root.join(&dir)) else {
            continue;
        };
        for entry in entries {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".golden") {
                goldens.push(format!("{dir}/{name}"));
            }
        }
    }
    goldens.sort();
    goldens
}

/// One golden line: where its token starts and ends in the sample, by byte
/// offset, its row, its capture, and its text as the golden quotes it.
struct Token<'a> {
    start: usize,
    end: usize,
    row: usize,
    capture: &'a str,
    text: &'a str,
}

/// The tokens of `golden`, whose sample is `sample`.
fn tokens<'a>(golden: &'a str, sample: &str) -> Vec<Token<'a>> {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(sample.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let offset = |row: usize, column: usize| line_starts[row - 1] + column - 1;
    let point = |point: &str| -> (usize, usize) {
        let (row, column) = point.split_once(':').unwrap();
        (row.parse().unwrap(), column.parse().unwrap())
    };
    golden
        .lines()
        .map(|line| {
            let (span, rest) = line.split_once(' ').unwrap();
            let (capture, text) = rest.split_once(' ').unwrap();
            let (from, to) = span.split_once('-').unwrap();
            let (row, column) = point(from);
            let (end_row, end_column) = if to.contains(':') {
                point(to)
            } else {
                (row, to.parse().unwrap())
            };
            Token {
                start: offset(row, column),
                end: offset(end_row, end_column),
                row,
                capture,
                text,
            }
        })
        .collect()
}

/// The role of `capture` by its longest prefix in [`ROLES`].
fn role(capture: &str) -> &'static str {
    ROLES
        .iter()
        .filter(|(prefix, ..)| matches_prefix(capture, prefix))
        .max_by_key(|(prefix, ..)| prefix.len())
        .unwrap_or_else(|| panic!("{capture} has a role in ROLES"))
        .1
}

/// Whether `prefix` is `capture` or a dotted prefix of it.
fn matches_prefix(capture: &str, prefix: &str) -> bool {
    capture == prefix
        || capture
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// The [`ALLOWED`] entry that covers `a` next to `b` in `golden` in `theme`.
fn allowed(theme: &str, golden: &str, a: &str, b: &str) -> bool {
    ALLOWED.iter().any(|&(in_theme, x, y, in_golden, _)| {
        (in_theme.is_empty() || in_theme == theme)
            && (in_golden.is_empty() || golden.ends_with(in_golden))
            && ((matches_prefix(a, x) && matches_prefix(b, y))
                || (matches_prefix(a, y) && matches_prefix(b, x)))
    })
}

/// Each capture's colour in `theme` as the editor draws it: the
/// highlight's ([`Highlight::from_capture`]) colour by the longest listed
/// prefix ([`resolve_theme`], as `fe_gpui::EditorTheme` builds its table),
/// or the editor's foreground when no prefix is listed.
fn colours(theme: &str) -> impl Fn(&str) -> Color {
    let theme = ThemeData::from_file(&themes::find(theme).unwrap().file());
    let (palette, warnings) = EditorPalette::for_theme(&theme);
    assert_eq!(warnings, Vec::<String>::new());
    let syntax: Vec<(&str, Color)> = (palette.syntax.iter())
        .map(|(name, color)| (name.as_str(), *color))
        .collect();
    let table = resolve_theme(&syntax);
    let foreground = palette.editor.foreground;
    move |capture| {
        let highlight =
            Highlight::from_capture(capture).unwrap_or_else(|| panic!("{capture} is a highlight"));
        table[highlight.index()].unwrap_or(foreground)
    }
}

/// Every finding in `theme`: neighbouring tokens of different roles in one
/// colour, not allowed, each as `<theme> <golden>:<row> <capture a>
/// "<text a>" / <capture b> "<text b>" = #rrggbb`.
fn findings(theme: &str, goldens: &[(String, String, String)]) -> Vec<String> {
    let colour = colours(theme);
    let mut findings = Vec::new();
    for (path, golden, sample) in goldens {
        // A token of spaces alone (an indent some grammars capture) draws
        // nothing, so it neither clashes nor parts its neighbours.
        let tokens: Vec<Token> = tokens(golden, sample)
            .into_iter()
            .filter(|token| !sample[token.start..token.end].trim().is_empty())
            .collect();
        for pair in tokens.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let between = &sample[a.end.min(b.start)..b.start];
            let neighbours = a.row == b.row
                && a.end <= b.start
                && between.bytes().all(|byte| byte == b' ' || byte == b'\t');
            if !neighbours || role(a.capture) == role(b.capture) {
                continue;
            }
            let (x, y) = (colour(a.capture), colour(b.capture));
            if x == y && !allowed(theme, path, a.capture, b.capture) {
                findings.push(format!(
                    "{theme} {path}:{} {} {} / {} {} = {x}",
                    a.row, a.capture, a.text, b.capture, b.text
                ));
            }
        }
    }
    findings
}

#[test]
fn every_grammar_golden_tells_its_roles_apart() {
    let root = repository();
    let goldens: Vec<(String, String, String)> = goldens()
        .into_iter()
        .map(|path| {
            let golden = fs::read_to_string(root.join(&path)).unwrap();
            let sample = fs::read_to_string(root.join(path.strip_suffix(".golden").unwrap()))
                .unwrap_or_else(|error| panic!("{path}'s sample: {error}"));
            (path, golden, sample)
        })
        .collect();
    assert!(
        goldens
            .iter()
            .any(|(path, ..)| path.starts_with("crates/fe-syntax"))
            && goldens
                .iter()
                .any(|(path, ..)| path.starts_with("extensions/")),
        "built-in and first-party goldens are read"
    );
    let mut failing = Vec::new();
    for &(theme, enforced) in THEMES {
        let found = findings(theme, &goldens);
        println!("{theme}: {} findings", found.len());
        for finding in &found {
            println!("{finding}");
        }
        if enforced {
            failing.extend(found);
        }
    }
    assert!(
        failing.is_empty(),
        "neighbouring tokens of different roles share a colour; change the theme, the \
         grammar's captures, or allow the pair in ALLOWED with a reason or card:\n{}",
        failing.join("\n")
    );
}

/// The allow-list's entries each give a reason or a follow-up card, and name
/// captures the role table knows, of different roles.
#[test]
fn every_allowed_pair_says_why() {
    for &(_, a, b, _, why) in ALLOWED {
        assert!(!why.trim().is_empty(), "{a} / {b} says why");
        assert_ne!(role(a), role(b), "{a} / {b} are of different roles");
    }
}
