//! The syntax diff's graph search: a region the unchanged pre-pass left is
//! matched token by token, and the search is bounded.

use std::{ops::Range, time::Instant};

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

/// Sorted and disjoint; matched pairs in order on both sides, with equal
/// text; replaced pairs in order, each side also novel.
fn check_invariants(diff: &SyntaxDiff, left: &str, right: &str) {
    let sorted = |ranges: &mut dyn Iterator<Item = &Range<usize>>| {
        let ranges: Vec<_> = ranges.collect();
        assert!(
            ranges.windows(2).all(|w| w[0].end <= w[1].start),
            "{ranges:?}"
        );
    };
    for (side, text) in [left, right].into_iter().enumerate() {
        sorted(&mut diff.novel[side].iter());
        for range in &diff.novel[side] {
            assert!(!range.is_empty(), "{range:?}");
            assert_eq!(text[range.clone()].trim(), &text[range.clone()]);
        }
    }
    sorted(&mut diff.matched.iter().map(|(l, _)| l));
    sorted(&mut diff.matched.iter().map(|(_, r)| r));
    for (l, r) in &diff.matched {
        assert_eq!(&left[l.clone()], &right[r.clone()]);
    }
    sorted(&mut diff.replaced.iter().map(|(l, _)| l));
    sorted(&mut diff.replaced.iter().map(|(_, r)| r));
    for (l, r) in &diff.replaced {
        assert!(diff.novel[0].contains(l), "{l:?}");
        assert!(diff.novel[1].contains(r), "{r:?}");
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

/// Every token of each side is matched or novel, and none is both.
fn assert_covered(diff: &SyntaxDiff, left: &str, right: &str) {
    let sides = [
        diff.matched
            .iter()
            .map(|(l, _)| l.clone())
            .collect::<Vec<_>>(),
        diff.matched.iter().map(|(_, r)| r.clone()).collect(),
    ];
    for (side, text) in [left, right].into_iter().enumerate() {
        let all = sides[side].iter().chain(&diff.novel[side]).cloned();
        assert_eq!(uncovered(text, all), "", "side {side}");
        for range in &diff.novel[side] {
            assert!(
                sides[side]
                    .iter()
                    .all(|m| m.end <= range.start || range.end <= m.start),
                "{range:?} both matched and novel"
            );
        }
    }
}

/// The matched left texts, in order.
fn matched_texts<'a>(diff: &SyntaxDiff, left: &'a str) -> Vec<&'a str> {
    diff.matched.iter().map(|(l, _)| &left[l.clone()]).collect()
}

#[test]
fn nested_argument_added_is_the_only_novel_token() {
    let left = "fn g() {\n    foo(bar(1), 2);\n}\n";
    let right = "fn g() {\n    foo(bar(1, 3), 2);\n}\n";
    let diff = diff_of("rust", left, right);
    assert_covered(&diff, left, right);
    assert!(
        diff.novel[0].is_empty(),
        "{:?}",
        texts(left, &diff.novel[0])
    );
    // Exactly `, 3`'s two tokens, the comma the one after `1`.
    let comma = right.find("1, 3").unwrap() + 1;
    assert_eq!(diff.novel[1], [comma..comma + 1, comma + 2..comma + 3]);
    // Everything on the left is matched: `foo`, `bar`, `1`, `2` and every
    // delimiter among it.
    assert_eq!(
        uncovered(left, diff.matched.iter().map(|(l, _)| l.clone())),
        ""
    );
    assert_eq!(
        matched_texts(&diff, left),
        [
            "fn", "g", "(", ")", "{", "foo", "(", "bar", "(", "1", ")", ",", "2", ")", ";", "}"
        ]
    );
}

#[test]
fn renamed_identifier_is_one_novel_atom_each_side() {
    let left = "fn f(a: u32, b: u32) {\n    let total = a + b;\n}\n";
    let right = "fn f(a: u32, b: u32) {\n    let sum = a + b;\n}\n";
    let diff = diff_of("rust", left, right);
    assert_covered(&diff, left, right);
    assert_eq!(texts(left, &diff.novel[0]), ["total"]);
    assert_eq!(texts(right, &diff.novel[1]), ["sum"]);

    // A rename inside a region the pre-pass can't pair up (a statement
    // turned into another kind) still costs only the renamed atom.
    let left = "fn f(a: u32, b: u32) -> u32 {\n    let total = a + b;\n    total\n}\n";
    let right = "fn f(a: u32, b: u32) -> u32 {\n    return a + b;\n}\n";
    let diff = diff_of("rust", left, right);
    assert_covered(&diff, left, right);
    assert_eq!(texts(left, &diff.novel[0]), ["let", "total", "=", "total"]);
    assert_eq!(texts(right, &diff.novel[1]), ["return"]);
}

#[test]
fn statement_inserted_mid_block_keeps_neighbours_matched() {
    let left = "function f(x) {\n  const a = g(x);\n  log(a, x);\n  return a;\n}\n";
    let right = "function f(x) {\n  const a = g(x);\n  if (a > 3) { warn(a); }\n  log(a, x);\n  return a;\n}\n";
    let diff = diff_of("javascript", left, right);
    assert_covered(&diff, left, right);
    assert!(
        diff.novel[0].is_empty(),
        "{:?}",
        texts(left, &diff.novel[0])
    );
    assert_eq!(
        texts(right, &diff.novel[1]),
        [
            "if", "(", "a", ">", "3", ")", "{", "warn", "(", "a", ")", ";", "}"
        ]
    );
    // Both neighbours whole.
    assert_eq!(
        uncovered(left, diff.matched.iter().map(|(l, _)| l.clone())),
        ""
    );

    // Where the inserted statement shares tokens with a neighbour, the
    // neighbour still matches whole and the copy is the novel one.
    let left = "function f() {\n  a(1);\n  b(2);\n}\n";
    let right = "function f() {\n  a(1);\n  a(3);\n  b(2);\n}\n";
    let diff = diff_of("javascript", left, right);
    assert_covered(&diff, left, right);
    assert!(diff.novel[0].is_empty());
    let novel: Vec<_> = diff.novel[1].iter().map(|r| r.start).collect();
    let second = right.find("a(3)").unwrap();
    assert!(
        novel.iter().all(|&at| at >= second && at < second + 5),
        "{novel:?}"
    );
}

/// A reworded comment is a replacement, not only novel: the pair is in
/// `replaced`. Each stays one novel atom too, as sd-01's
/// `changed_comment_is_one_atom` has it, and out of `matched`, whose texts
/// are equal.
#[test]
fn comment_reworded_is_replaced_not_novel() {
    for (name, left, right, old, new) in [
        (
            "rust",
            "fn f() {\n    // keep the cache warm before the first request\n    a();\n}\n",
            "fn f() {\n    // keep the cache hot before the first request\n    a();\n}\n",
            "// keep the cache warm before the first request",
            "// keep the cache hot before the first request",
        ),
        (
            "javascript",
            "f();\n/* retry the\n   request twice */\ng();\n",
            "f();\n/* retry the\n   request thrice */\ng();\n",
            "/* retry the\n   request twice */",
            "/* retry the\n   request thrice */",
        ),
    ] {
        let diff = diff_of(name, left, right);
        assert_covered(&diff, left, right);
        let pairs: Vec<_> = diff
            .replaced
            .iter()
            .map(|(l, r)| (&left[l.clone()], &right[r.clone()]))
            .collect();
        assert_eq!(pairs, [(old, new)], "{name}");
        // One atom each, as sd-01 has it; nothing else novel.
        assert_eq!(texts(left, &diff.novel[0]), [old], "{name}");
        assert_eq!(texts(right, &diff.novel[1]), [new], "{name}");
    }

    // Comments with nothing in common aren't paired.
    let left = "fn f() {\n    // aaaa\n    a();\n}\n";
    let right = "fn f() {\n    // zzzzzzzzzzzzzzzz\n    a();\n}\n";
    let diff = diff_of("rust", left, right);
    assert!(diff.replaced.is_empty(), "{:?}", diff.replaced);
    assert_eq!(texts(left, &diff.novel[0]), ["// aaaa"]);
}

/// Two different functions of `count` statements: `let`s on the left,
/// calls on the right, so the pre-pass pairs none of them and the body is
/// one region.
fn functions(count: usize) -> (String, String) {
    let function = |statement: &dyn Fn(usize) -> String| {
        let body: String = (0..count).map(statement).collect();
        format!("fn f() {{\n{body}}}\n")
    };
    (
        function(&|i| format!("    let a{i} = a({i}) + {i};\n")),
        function(&|i| format!("    b({i}, a{i});\n")),
    )
}

#[test]
fn graph_limit_falls_back() {
    let rust = language("rust");
    let (left, right) = functions(40);
    let small = Limits {
        max_vertices: 50,
        ..Limits::default()
    };
    assert_eq!(
        syntax_diff(rust, &left, &right, &small, || false),
        Err(Fallback::GraphLimit)
    );
    // A limit each side lowers under, but the search goes past.
    let lowers = Limits {
        max_vertices: 2_000,
        ..Limits::default()
    };
    assert_eq!(
        syntax_diff(rust, &left, &right, &lowers, || false),
        Err(Fallback::GraphLimit)
    );
    // Under the limit, it diffs (smaller, to keep a debug build quick).
    let (left, right) = functions(15);
    let fits = Limits {
        max_vertices: 200_000,
        ..Limits::default()
    };
    assert!(syntax_diff(rust, &left, &right, &fits, || false).is_ok());
}

#[test]
fn deadline_falls_back() {
    let rust = language("rust");
    let (left, right) = functions(40);
    let mut asked = 0;
    let result = syntax_diff(rust, &left, &right, &Limits::default(), || {
        asked += 1;
        asked > 1
    });
    assert_eq!(result, Err(Fallback::OutOfTime));

    // And the search itself asks: stopping at any ask after the pre-pass
    // stops the diff.
    let (left, right) = functions(15);
    let mut asks = 0;
    syntax_diff(rust, &left, &right, &Limits::default(), || {
        asks += 1;
        false
    })
    .unwrap();
    // A few during parsing and the pre-pass; the rest are the search's.
    assert!(asks > 10, "{asks}");
    for stop_at in [asks / 2, asks - 1, asks] {
        let mut asked = 0;
        let result = syntax_diff(rust, &left, &right, &Limits::default(), || {
            asked += 1;
            asked >= stop_at
        });
        assert_eq!(result, Err(Fallback::OutOfTime), "{stop_at} of {asks}");
    }
}

/// `count` ten-row functions.
fn module(count: usize) -> String {
    (0..count)
        .map(|i| {
            format!(
                "fn f{i}(x: u32) -> u32 {{\n    let a = x + {i};\n    let b = a * 2;\n    \
                 if b > 10 {{\n        return b - 1;\n    }}\n    // note {i}\n    \
                 helper(a, b, {i})\n}}\n\n"
            )
        })
        .collect()
}

#[test]
fn large_region_stays_cheap() {
    let left = module(200);
    assert_eq!(left.lines().count(), 2000);
    // 40 edits, one every fifth function, of four kinds.
    let mut right = left.clone();
    for (n, i) in (0..200).step_by(5).enumerate() {
        let head = format!("fn f{i}(x: u32) -> u32 {{\n");
        let at = right.find(&head).unwrap() + head.len();
        let end = at + right[at..].find("\n}\n").unwrap();
        let body = right[at..end].to_owned();
        let edited = match n % 4 {
            0 => body.replace("let b = a * 2;", "let b = a * 3 + x;"),
            1 => body.replace("    if b > 10", "    log(a);\n    if b > 10"),
            2 => body.replace(&format!("// note {i}"), &format!("// a note on {i}")),
            _ => body.replace(&format!("helper(a, b, {i})"), &format!("helper(b, a, {i})")),
        };
        assert_ne!(body, edited);
        right.replace_range(at..end, &edited);
    }
    assert_eq!(right.lines().count(), 2010);
    let started = Instant::now();
    let diff = diff_of("rust", &left, &right);
    let took = started.elapsed();
    assert!(took.as_secs_f64() < 2.0, "{took:?}");
    assert_covered(&diff, &left, &right);
    // Each edit's tokens only: 10 × (`3`, `+`, `x` and `2`), 10 × `log(a);`,
    // 10 comments a side, 10 × a swapped argument pair.
    assert_eq!(diff.replaced.len(), 10);
    let novel = diff.novel[0].len() + diff.novel[1].len();
    assert!(novel <= 10 * 4 + 10 * 5 + 20 + 10 * 4, "{novel}");
}
