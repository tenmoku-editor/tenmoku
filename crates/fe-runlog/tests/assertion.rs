//! Failed assertions read from test output. `assert_current.txt` is the
//! `fails_eq` block of the recorded `libtest_mixed.txt` (Rust 1.98);
//! `assert_legacy.txt` is the same failure as Rust before 1.73 wrote it
//! (`core::panicking::assert_failed_inner` and the `panicked at '…', loc`
//! panic line of those versions), written by hand: no older toolchain is
//! installed to record it.

use fe_runlog::{AssertOp, Assertion};

#[test]
fn current_and_legacy_assert_eq_forms() {
    let expected = Some(Assertion {
        op: AssertOp::Eq,
        left: "[1, 2]".to_owned(),
        right: "[1, 3]".to_owned(),
        message: Some("lists differ for x".to_owned()),
    });
    assert_eq!(
        Assertion::parse(include_str!("fixtures/assert_current.txt")),
        expected
    );
    assert_eq!(
        Assertion::parse(include_str!("fixtures/assert_legacy.txt")),
        expected
    );

    // assert_ne!, without a message, in both forms.
    let ne = Some(Assertion {
        op: AssertOp::Ne,
        left: "2".to_owned(),
        right: "2".to_owned(),
        message: None,
    });
    assert_eq!(
        Assertion::parse(
            "\nthread 'fails_ne' (1316144) panicked at crates/fe-runlog/tests/sample.rs:12:5:\n\
             assertion `left != right` failed\n  left: 2\n right: 2\n"
        ),
        ne
    );
    assert_eq!(
        Assertion::parse(
            "thread 'fails_ne' panicked at 'assertion failed: `(left != right)`\n  \
             left: `2`,\n right: `2`', src/lib.rs:12:5\n\
             note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
        ),
        ne
    );
    assert_eq!(AssertOp::Ne.symbol(), "!=");
}

#[test]
fn multiline_values_are_kept() {
    // Recorded: a value whose Debug writes two lines.
    let current = Assertion::parse(
        "\nthread 'fails_multiline' (1316456) panicked at crates/fe-runlog/tests/sample.rs:26:5:\n\
         assertion `left == right` failed\n  left: first line\nsecond line\n right: first line\nsecond line\n\
         note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
    )
    .expect("an assertion");
    assert_eq!(current.left, "first line\nsecond line");
    assert_eq!(current.right, "first line\nsecond line");
    assert_eq!(current.message, None);

    // A message over two lines, and a pretty-printed value, at the end of
    // the output.
    let message = Assertion::parse(
        "thread 't' panicked at src/lib.rs:1:1:\n\
         assertion `left == right` failed: first\nsecond\n  left: Point {\n    x: 1,\n}\n right: Point {\n    x: 2,\n}",
    )
    .expect("an assertion");
    assert_eq!(message.message.as_deref(), Some("first\nsecond"));
    assert_eq!(message.left, "Point {\n    x: 1,\n}");
    assert_eq!(message.right, "Point {\n    x: 2,\n}");

    // The legacy form, with and without a message.
    let legacy = Assertion::parse(
        "thread 't' panicked at 'assertion failed: `(left == right)`\n  \
         left: `first line\nsecond line`,\n right: `third line\nfourth line`: why\nnot', src/lib.rs:3:9\n",
    )
    .expect("an assertion");
    assert_eq!(legacy.left, "first line\nsecond line");
    assert_eq!(legacy.right, "third line\nfourth line");
    assert_eq!(legacy.message.as_deref(), Some("why\nnot"));

    let legacy = Assertion::parse(
        "thread 't' panicked at 'assertion failed: `(left == right)`\n  \
         left: `a\nb`,\n right: `c\nd`', src/lib.rs:3:9\n",
    )
    .expect("an assertion");
    assert_eq!(
        (legacy.left.as_str(), legacy.right.as_str()),
        ("a\nb", "c\nd")
    );
    assert_eq!(legacy.message, None);
}

#[test]
fn a_non_assertion_panic_is_none() {
    // Recorded.
    assert_eq!(
        Assertion::parse(
            "\nthread 'panics_plainly' (1316146) panicked at crates/fe-runlog/tests/sample.rs:31:5:\n\
             not an assertion\n"
        ),
        None
    );
    // `assert!`, in both forms, and a test that returned an error.
    assert_eq!(
        Assertion::parse("thread 't' panicked at src/lib.rs:1:1:\nassertion failed: x > 1\n"),
        None
    );
    assert_eq!(
        Assertion::parse("thread 't' panicked at 'assertion failed: x > 1', src/lib.rs:1:1\n"),
        None
    );
    assert_eq!(Assertion::parse("Error: \"no such file\"\n"), None);
    assert_eq!(Assertion::parse(""), None);
}

/// The values and message read from `output`.
fn read(output: &str) -> (String, String, Option<String>) {
    let assertion = Assertion::parse(output).expect("an assertion");
    (assertion.left, assertion.right, assertion.message)
}

fn parts(left: &str, right: &str, message: Option<&str>) -> (String, String, Option<String>) {
    (
        left.to_owned(),
        right.to_owned(),
        message.map(str::to_owned),
    )
}

#[test]
fn the_next_panic_ends_the_right_value() {
    // As Rust 1.98 writes it once an earlier panic has taken the backtrace
    // note: none follows.
    let current = "\nthread 'two_panics' (3294360) panicked at crates/fe-runlog/tests/sample.rs:28:41:\n\
                   assertion `left == right` failed\n  left: 1\n right: 2\n\n\
                   thread 'two_panics' (3294360) panicked at crates/fe-runlog/tests/sample.rs:29:5:\n\
                   again\n";
    assert_eq!(read(current), parts("1", "2", None));

    // With a message, and a second assertion after it: the first is read.
    // Rust 1.73 to 1.90 leave the thread's id out.
    let two = "thread 't' panicked at src/lib.rs:1:1:\n\
               assertion `left == right` failed: first\n  left: 1\n right: 2\n\
               thread '<unnamed>' panicked at src/lib.rs:2:2:\n\
               assertion `left == right` failed: second\n  left: 3\n right: 4\n";
    assert_eq!(read(two), parts("1", "2", Some("first")));

    // The legacy form's location ends it; without one, the next panic does.
    let legacy = "thread 't' panicked at 'assertion failed: `(left == right)`\n  \
                  left: `1`,\n right: `2`\n\
                  thread 't' panicked at src/lib.rs:2:2:\nagain\n";
    assert_eq!(read(legacy), parts("1", "2", None));

    // A panic a message quotes, a child process's, doesn't end it.
    let quoted = "thread 't' panicked at src/lib.rs:1:1:\n\
                  assertion `left == right` failed: the child said:\n\
                  thread 'main' panicked at src/main.rs:2:2:\nboom\n\
                  note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n  \
                  left: 101\n right: 0\n";
    assert_eq!(
        read(quoted),
        parts(
            "101",
            "0",
            Some(
                "the child said:\nthread 'main' panicked at src/main.rs:2:2:\nboom\n\
                 note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"
            )
        )
    );
}

#[test]
fn a_message_can_hold_the_labels() {
    let output = "thread 't' panicked at src/lib.rs:1:1:\n\
                  assertion `left == right` failed: diagnostic\n  left: annotation\n  \
                  left: 1\n right: 2\n";
    assert_eq!(
        read(output),
        parts("1", "2", Some("diagnostic\n  left: annotation"))
    );

    let both = "thread 't' panicked at src/lib.rs:1:1:\n\
                assertion `left != right` failed: was\n  left: a\n right: b\n  \
                left: 1\n right: 1\n\
                thread 't' panicked at src/lib.rs:2:2:\nagain\n";
    assert_eq!(
        read(both),
        parts("1", "1", Some("was\n  left: a\n right: b"))
    );
}

/// A legacy `assert_eq!` panic with `right` as its right value.
fn legacy(right: &str, message: Option<&str>) -> String {
    let message = message.map(|m| format!(": {m}")).unwrap_or_default();
    format!(
        "thread 't' panicked at 'assertion failed: `(left == right)`\n  \
         left: `1`,\n right: `{right}`{message}', src/lib.rs:3:9\n"
    )
}

#[test]
fn a_legacy_right_value_can_hold_the_message_delimiter() {
    for right in [
        r#""a`: b""#,
        r#""\"`: \\""#,
        r#"('"', "a`: b")"#,
        r#"['\'', '\\', '\u{1b}', '"', '`']"#,
        r#"Name { it's: "`: " }"#,
    ] {
        for message in [None, Some("why"), Some(r#"said "no`: never"#)] {
            assert_eq!(
                read(&legacy(right, message)),
                parts("1", right, message),
                "{right} {message:?}"
            );
        }
    }
    // A hand-written `Debug` with a quote of its own: the first delimiter.
    assert_eq!(
        read(&legacy(r#"6" pipe"#, Some("why"))),
        parts("1", r#"6" pipe"#, Some("why"))
    );
}
