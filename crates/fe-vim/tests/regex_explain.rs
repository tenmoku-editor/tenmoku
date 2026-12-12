//! The find bar's regex explained (`search::explain`): each part of a
//! pattern with its span, depth and sentence; an invalid pattern's error at
//! its span; and a match's capture groups (`Pattern::groups_at`).

use std::ops::Range;

use fe_text::Text;
use fe_vim::search::{
    Deadline, FindQuery, Pattern,
    explain::{Group, Located, Reference, explain, missing_groups, rules},
};

/// Each part as (its source, depth, sentence).
fn parts(pattern: &str) -> Vec<(&str, u32, String)> {
    let parts = explain(pattern).unwrap_or_else(|error| panic!("{pattern}: {error:?}"));
    (parts.into_iter())
        .map(|part| (&pattern[part.span], part.depth, part.text))
        .collect()
}

fn owned(expected: &[(&'static str, u32, &str)]) -> Vec<(&'static str, u32, String)> {
    (expected.iter())
        .map(|&(source, depth, text)| (source, depth, text.to_owned()))
        .collect()
}

#[test]
fn dates_are_two_groups_of_digits() {
    let pattern = r"(\d{4})-(\d\d)";
    assert_eq!(
        parts(pattern),
        owned(&[
            (r"(\d{4})", 0, "group 1:"),
            (r"\d{4}", 1, "a digit, exactly 4 times"),
            ("-", 0, "the text `-`"),
            (r"(\d\d)", 0, "group 2:"),
            (r"\d", 1, "a digit"),
            (r"\d", 1, "a digit"),
        ])
    );
    let spans: Vec<Range<usize>> = (explain(pattern).unwrap().into_iter())
        .map(|part| part.span)
        .collect();
    assert_eq!(spans, [0..7, 1..6, 7..8, 8..14, 9..11, 11..13]);
    let groups: Vec<Option<Group>> = (explain(pattern).unwrap().into_iter())
        .map(|part| part.group)
        .collect();
    assert_eq!(
        groups,
        [
            Some(Group::Number(1)),
            None,
            None,
            Some(Group::Number(2)),
            None,
            None
        ]
    );
}

#[test]
fn a_named_group_or_a_lazy_repeat() {
    let pattern = r"(?P<year>\d+)|x*?";
    assert_eq!(
        parts(pattern),
        owned(&[
            (pattern, 0, "one of these alternatives:"),
            (r"(?P<year>\d+)", 1, "group 1, year:"),
            (r"\d+", 2, "a digit, one or more times"),
            ("|", 1, "or"),
            (
                "x*?",
                1,
                "the text `x`, zero or more times, as few as possible"
            ),
        ])
    );
    let group = explain(pattern).unwrap()[1].group.clone();
    assert_eq!(
        group,
        Some(Group::Named {
            number: 1,
            name: "year".into()
        })
    );
}

#[test]
fn a_negated_set_at_the_end() {
    assert_eq!(
        parts(r"[^a-z\s]+$"),
        owned(&[
            (
                r"[^a-z\s]+",
                0,
                "one character not of: `a` to `z`, a whitespace character, one or more times"
            ),
            ("$", 0, "the end of the line"),
        ])
    );
}

#[test]
fn flags_then_a_word() {
    assert_eq!(
        parts(r"(?i)foo\b"),
        owned(&[
            ("(?i)", 0, "from here on, ignoring case"),
            ("foo", 0, "the text `foo`"),
            (r"\b", 0, "a word boundary"),
        ])
    );
}

#[test]
fn a_unicode_class_then_any_character() {
    assert_eq!(
        parts(r"\p{Greek}."),
        owned(&[
            (r"\p{Greek}", 0, "a character in Unicode's Greek"),
            (".", 0, "any character but a line break"),
        ])
    );
}

/// One pattern for each kind of part the find bar's syntax has: each says
/// something.
#[test]
fn every_kind_has_a_sentence() {
    let patterns = [
        // Literals, `.`, classes.
        "a",
        "abc",
        r"\t",
        ".",
        r"\d",
        r"\D",
        r"\w",
        r"\W",
        r"\s",
        r"\S",
        "[a-z]",
        "[^a-z]",
        "[[:alpha:]]",
        "[[:^alpha:]]",
        r"[a-z&&[^aeiou]]",
        r"[a-z--b]",
        r"[a-z~~b]",
        r"\p{Greek}",
        r"\P{Greek}",
        r"\pL",
        r"\p{Script=Greek}",
        // Anchors.
        "^",
        "$",
        r"\b",
        r"\B",
        r"\A",
        r"\z",
        r"\b{start}",
        r"\b{end}",
        r"\b{start-half}",
        r"\b{end-half}",
        // Alternation.
        "a|b",
        "a|",
        // Repetition, greedy and lazy.
        "a*",
        "a+",
        "a?",
        "a{2}",
        "a{1}",
        "a{2,}",
        "a{1,}",
        "a{2,3}",
        "a*?",
        "a+?",
        "a??",
        "a{2}?",
        "a{2,}?",
        "a{2,3}?",
        "(ab)*",
        "(ab)*?",
        // Groups.
        "(a)",
        "(?P<x>a)",
        "(?<x>a)",
        "(?:a)",
        "(?i:a)",
        "()",
        // Flags.
        "(?i)a",
        "(?-i)a",
        "(?m)a",
        "(?s)a",
        "(?U)a",
        "(?u)a",
        "(?-u)a",
        "(?x)a",
        "(?R)a",
        "(?-msUxR)a",
    ];
    for pattern in patterns {
        let parts = explain(pattern).unwrap_or_else(|error| panic!("{pattern}: {error:?}"));
        assert!(!parts.is_empty(), "{pattern}");
        for part in &parts {
            assert!(!part.text.is_empty(), "{pattern}: {part:?}");
            assert!(part.span.end <= pattern.len(), "{pattern}: {part:?}");
        }
    }
}

#[test]
fn errors_say_where() {
    let error = explain("(ab").unwrap_err();
    assert_eq!(error.span, 0..1, "the open group: {error:?}");
    assert!(!error.message.is_empty());

    let Located { message, span } = explain("a{2,1}").unwrap_err();
    assert_eq!(&"a{2,1}"[span], "{2,1}", "the bad repetition: {message}");

    // One `regex` refuses past the syntax: a property it doesn't know.
    let error = explain(r"x\p{Nope}").unwrap_err();
    assert_eq!(&r"x\p{Nope}"[error.span], r"\p{Nope}");
}

#[test]
fn the_bars_rules_are_said_once() {
    let mut query = FindQuery {
        text: "a".into(),
        regex: true,
        ..FindQuery::default()
    };
    assert_eq!(
        rules(&query),
        [
            r"Matched one line at a time, so \n never matches.",
            "Case is ignored."
        ]
    );
    query.match_case = true;
    query.whole_word = true;
    assert_eq!(
        rules(&query),
        [
            r"Matched one line at a time, so \n never matches.",
            "Case must match.",
            "Only whole words match."
        ]
    );
}

fn regex(pattern: &str) -> Pattern {
    Pattern::from_query(&FindQuery {
        text: pattern.into(),
        regex: true,
        match_case: true,
        whole_word: false,
    })
    .unwrap()
}

#[test]
fn groups_at_a_match() {
    let text = Text::new("2024-12");
    let pattern = regex(r"(\d{4})-(\d\d)");
    assert_eq!(
        pattern.groups_at(&text, 0..7, &Deadline::new()),
        Some(vec![
            ("$1".to_owned(), Some(0..4)),
            ("$2".to_owned(), Some(5..7))
        ])
    );
    // Not a match: none.
    assert_eq!(pattern.groups_at(&text, 0..4, &Deadline::new()), None);

    // On a later row, in the text's offsets; an optional group that didn't
    // match is `None`; a named one is named.
    let text = Text::new("x\n2024\n");
    let pattern = regex(r"(?P<year>\d{4})(-\d\d)?");
    assert_eq!(
        pattern.groups_at(&text, 2..6, &Deadline::new()),
        Some(vec![("${year}".to_owned(), Some(2..6)), ("$2".to_owned(), None)])
    );

    // Only a match a search takes: one Whole Word rejects has none, nor
    // does one overlapping the match before it.
    let whole = Pattern::from_query(&FindQuery {
        text: "(foo)".into(),
        regex: true,
        match_case: true,
        whole_word: true,
    })
    .unwrap();
    assert_eq!(whole.groups_at(&Text::new("foobar"), 0..3, &Deadline::new()), None);
    assert_eq!(
        whole.groups_at(&Text::new("a foo"), 2..5, &Deadline::new()),
        Some(vec![("$1".to_owned(), Some(2..5))])
    );
    let text = Text::new("aaa");
    let pattern = regex("(aa)");
    assert_eq!(pattern.groups_at(&text, 1..3, &Deadline::new()), None);
    assert_eq!(
        pattern.groups_at(&text, 0..2, &Deadline::new()),
        Some(vec![("$1".to_owned(), Some(0..2))])
    );

    // A deadline that has passed, as a stopped lookup's has: none, and it
    // says so.
    let stopped = Deadline::cancelled_by(|| true);
    assert_eq!(pattern.groups_at(&text, 0..2, &stopped), None);
    assert!(stopped.ran_out());
}

#[test]
fn missing_groups_are_found() {
    let pattern = regex(r"(?P<year>\d{4})-(\d\d)");
    assert_eq!(missing_groups(&pattern, "$2/$1 ${year} $0 $&"), []);
    assert_eq!(
        missing_groups(&pattern, r"$3 $$4 \$5 ${month} $3 ${7}"),
        [
            Reference::Number(3),
            Reference::Number(5),
            Reference::Name("month".into()),
            Reference::Number(7),
        ]
    );
}
