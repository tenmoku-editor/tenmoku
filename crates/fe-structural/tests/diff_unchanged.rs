//! The syntax diff's unchanged pre-pass: reformatting has no novel tokens,
//! an edit's novel tokens are the ones it changed.

use std::ops::Range;

use fe_structural::{Fallback, Limits, SyntaxDiff, syntax_diff};

fn language(name: &str) -> &'static fe_syntax::Language {
    fe_syntax::language_by_name(name).expect("a default feature of fe-syntax")
}

fn diff_of(name: &str, left: &str, right: &str) -> SyntaxDiff {
    let diff = syntax_diff(language(name), left, right, &Limits::default(), || false)
        .unwrap_or_else(|fallback| panic!("{name}: fell back: {fallback:?}"));
    check_invariants(&diff, left, right);
    diff
}

/// Sorted, disjoint, never whitespace; matched pairs in order on both
/// sides, with equal text.
fn check_invariants(diff: &SyntaxDiff, left: &str, right: &str) {
    for (side, text) in [left, right].into_iter().enumerate() {
        let novel = &diff.novel[side];
        assert!(
            novel.windows(2).all(|w| w[0].end <= w[1].start),
            "{novel:?}"
        );
        for range in novel {
            assert!(!range.is_empty(), "{range:?}");
            assert!(!text[range.clone()].trim().is_empty(), "{range:?}");
            assert_eq!(text[range.clone()].trim(), &text[range.clone()]);
        }
    }
    for pair in diff.matched.windows(2) {
        assert!(pair[0].0.end <= pair[1].0.start, "{pair:?}");
        assert!(pair[0].1.end <= pair[1].1.start, "{pair:?}");
    }
    for (l, r) in &diff.matched {
        assert_eq!(&left[l.clone()], &right[r.clone()]);
    }
}

fn texts<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|range| &text[range.clone()]).collect()
}

/// The non-whitespace bytes of `text` in none of `ranges`.
fn uncovered(text: &str, ranges: impl IntoIterator<Item = Range<usize>>) -> String {
    let mut covered = vec![false; text.len()];
    for range in ranges {
        covered[range].fill(true);
    }
    text.char_indices()
        .filter(|&(at, c)| !c.is_whitespace() && !covered[at])
        .map(|(_, c)| c)
        .collect()
}

/// Nothing novel, and every token of both sides matched.
fn assert_all_matched(diff: &SyntaxDiff, left: &str, right: &str) {
    assert!(
        diff.novel[0].is_empty(),
        "{:?}",
        texts(left, &diff.novel[0])
    );
    assert!(
        diff.novel[1].is_empty(),
        "{:?}",
        texts(right, &diff.novel[1])
    );
    assert_eq!(
        uncovered(left, diff.matched.iter().map(|(l, _)| l.clone())),
        ""
    );
    assert_eq!(
        uncovered(right, diff.matched.iter().map(|(_, r)| r.clone())),
        ""
    );
}

/// Whether a left `text` is matched to a right `text`.
fn is_matched(diff: &SyntaxDiff, left: &str, right: &str, text: &str) -> bool {
    diff.matched
        .iter()
        .any(|(l, r)| &left[l.clone()] == text && &right[r.clone()] == text)
}

#[test]
fn reindented_block_has_no_novel_tokens() {
    let left = "\
fn main() {
    let x = compute(1, 2);
    if x > 3 {
        println!(\"{x}\");
    }
    // done
}
";
    let right: String = left
        .lines()
        .map(|line| match line.strip_prefix("    ") {
            Some(body) => format!("        {body}\n"),
            None => format!("{line}\n"),
        })
        .collect();
    assert_ne!(left, right);
    let diff = diff_of("rust", left, &right);
    assert_all_matched(&diff, left, &right);
}

#[test]
fn reformatted_arguments_have_no_novel_tokens() {
    for (name, left, right) in [
        (
            "rust",
            "fn g() {\n    f(a, b, c);\n}\n",
            "fn g() {\n    f(\n        a,\n        b,\n        c\n    );\n}\n",
        ),
        ("python", "f(a, b, c)\n", "f(\n    a,\n    b,\n    c\n)\n"),
        ("javascript", "f(a, b, c);\n", "f(\n  a,\n  b,\n  c\n);\n"),
    ] {
        let diff = diff_of(name, left, right);
        assert_all_matched(&diff, left, right);
    }
}

#[test]
fn added_argument_is_the_only_novel_token() {
    for (name, left, right) in [
        (
            "rust",
            "fn g() {\n    f(a, b);\n}\n",
            "fn g() {\n    f(a, x, b);\n}\n",
        ),
        ("python", "f(a, b)\n", "f(a, x, b)\n"),
        ("javascript", "f(a, b);\n", "f(a, x, b);\n"),
    ] {
        let diff = diff_of(name, left, right);
        assert!(
            diff.novel[0].is_empty(),
            "{name}: {:?}",
            texts(left, &diff.novel[0])
        );
        let mut novel = texts(right, &diff.novel[1]);
        novel.sort_unstable();
        assert_eq!(novel, [",", "x"], "{name}");
        // The comma is next to the `x`.
        let x = right.find('x').unwrap();
        assert!(
            diff.novel[1]
                .iter()
                .any(|range| range.start == x + 1 || range.end + 1 == x),
            "{name}: {:?}",
            diff.novel[1]
        );
        assert!(is_matched(&diff, left, right, "a"), "{name}");
        assert!(is_matched(&diff, left, right, "b"), "{name}");
        assert!(is_matched(&diff, left, right, "f"), "{name}");
    }
}

#[test]
fn wrapped_in_if_is_novel_at_the_wrapper() {
    let left = "fn f() {\n    a();\n    b(1, 2);\n}\n";
    let right = "fn f() {\n    if ok {\n        a();\n        b(1, 2);\n    }\n}\n";
    let diff = diff_of("rust", left, right);
    assert!(
        diff.novel[0].is_empty(),
        "{:?}",
        texts(left, &diff.novel[0])
    );
    assert_eq!(texts(right, &diff.novel[1]), ["if", "ok", "{", "}"]);
    // The `{` and `}` novel are the `if`'s.
    let open = right.find("ok {").unwrap() + 3;
    assert_eq!(diff.novel[1][2], open..open + 1);
    assert_eq!(
        uncovered(left, diff.matched.iter().map(|(l, _)| l.clone())),
        ""
    );

    // Python, where the wrapped code is indented further.
    let left = "def f():\n    a()\n    b(1, 2)\n";
    let right = "def f():\n    if ok:\n        a()\n        b(1, 2)\n";
    let diff = diff_of("python", left, right);
    assert!(
        diff.novel[0].is_empty(),
        "{:?}",
        texts(left, &diff.novel[0])
    );
    assert_eq!(texts(right, &diff.novel[1]), ["if", "ok", ":"]);
    assert_eq!(
        uncovered(left, diff.matched.iter().map(|(l, _)| l.clone())),
        ""
    );

    // And unwrapped again: the other way round.
    let diff = diff_of("python", right, left);
    assert_eq!(texts(right, &diff.novel[0]), ["if", "ok", ":"]);
    assert!(diff.novel[1].is_empty());
}

#[test]
fn changed_comment_is_one_atom() {
    for (name, left, right, old, new) in [
        (
            "rust",
            "fn f() {\n    // the quick brown fox jumps\n    a();\n}\n",
            "fn f() {\n    // the quick red fox jumps\n    a();\n}\n",
            "// the quick brown fox jumps",
            "// the quick red fox jumps",
        ),
        (
            "python",
            "def f():\n    # the quick brown fox jumps\n    a()\n",
            "def f():\n    # the quick red fox jumps\n    a()\n",
            "# the quick brown fox jumps",
            "# the quick red fox jumps",
        ),
        (
            "javascript",
            "/* the quick\n   brown fox */\nf();\n",
            "/* the quick\n   red fox */\nf();\n",
            "/* the quick\n   brown fox */",
            "/* the quick\n   red fox */",
        ),
    ] {
        let diff = diff_of(name, left, right);
        assert_eq!(texts(left, &diff.novel[0]), [old], "{name}");
        assert_eq!(texts(right, &diff.novel[1]), [new], "{name}");
        assert!(is_matched(&diff, left, right, "a") || is_matched(&diff, left, right, "f"));
    }
}

#[test]
fn too_large_and_no_parse_fall_back() {
    let rust = language("rust");
    let text = "fn main() { let x = 1; }\n";
    let small = Limits {
        max_bytes: 10,
        ..Limits::default()
    };
    assert_eq!(
        syntax_diff(rust, text, "fn f() {}", &small, || false),
        Err(Fallback::TooLarge)
    );
    assert_eq!(
        syntax_diff(rust, "fn f() {}", text, &small, || false),
        Err(Fallback::TooLarge)
    );

    let mut asked = 0;
    let stopped = syntax_diff(rust, text, text, &Limits::default(), || {
        asked += 1;
        true
    });
    assert_eq!(stopped, Err(Fallback::OutOfTime));
    // Asked once: the answer sticks.
    assert_eq!(asked, 1);

    let garbage = "fn f() { a(); }\n@@ ## $$ %% ^^ ~~ `` @@ ## $$ %% ^^ ~~ `` @@ ## $$ %% ^^\n";
    assert_eq!(
        syntax_diff(rust, text, garbage, &Limits::default(), || false),
        Err(Fallback::TooManyErrors)
    );
    // Within the share it may have, it diffs.
    let lenient = Limits {
        max_error_share: 1.0,
        ..Limits::default()
    };
    assert!(syntax_diff(rust, text, garbage, &lenient, || false).is_ok());
}

#[test]
fn out_of_time_is_asked_up_to_the_end() {
    // T880 F2: the clock running out at its last ask still stops the diff.
    let rust = language("rust");
    let left = "fn f() {\n    a(1);\n    b(2);\n}\n";
    let right = "fn f() {\n    if ok {\n        a(1);\n    }\n    b(3);\n}\n";
    let mut asks = 0;
    syntax_diff(rust, left, right, &Limits::default(), || {
        asks += 1;
        false
    })
    .unwrap();
    assert!(asks > 2, "{asks}");
    for stop_at in 1..=asks {
        let mut asked = 0;
        let result = syntax_diff(rust, left, right, &Limits::default(), || {
            asked += 1;
            asked >= stop_at
        });
        assert_eq!(
            result,
            Err(Fallback::OutOfTime),
            "stopping at ask {stop_at}"
        );
    }
}
