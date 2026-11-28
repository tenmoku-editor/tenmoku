//! `cargo test`'s human output. The fixture `libtest_mixed.txt` is a real
//! `cargo test -p fe-runlog --no-fail-fast 2>&1` run, recorded with a
//! temporary `tests/sample.rs` and doc tests that pass, fail and are ignored.

use fe_runlog::{Assertion, LibtestParser, TestEvent, TestEventKind, TestId, TestOutputParser};

const MIXED: &str = include_str!("fixtures/libtest_mixed.txt");
const A: &str = "a-0123456789abcdef";

fn event(binary: &str, name: &str, kind: TestEventKind) -> TestEvent {
    TestEvent::new(TestId::new(binary, name), kind)
}

fn planned(binary: &str, count: usize) -> TestEvent {
    event(binary, "", TestEventKind::Planned(count))
}

fn passed(binary: &str, name: &str) -> TestEvent {
    event(binary, name, TestEventKind::Passed { secs: None })
}

fn ignored(binary: &str, name: &str) -> TestEvent {
    event(binary, name, TestEventKind::Ignored)
}

fn failed(binary: &str, name: &str, output: &str) -> TestEvent {
    event(
        binary,
        name,
        TestEventKind::Failed {
            output: output.to_owned(),
        },
    )
}

#[test]
fn parses_a_recorded_cargo_test_run() {
    let events = LibtestParser::new().parse_all(MIXED);

    let doc = "Doc-tests fe_runlog";
    let sample = "sample-211b8a933b66638e";
    let expected = vec![
        planned("fe_runlog-7689c8cf0503661c", 0),
        planned(sample, 8),
        ignored(sample, "ignored"),
        ignored(sample, "ignored_with_reason"),
        passed(sample, "inner::nested_passes"),
        passed(sample, "passes"),
        failed(
            sample,
            "fails_eq",
            "some output first\n\
             \n\
             thread 'fails_eq' (1316142) panicked at crates/fe-runlog/tests/sample.rs:7:5:\n\
             assertion `left == right` failed: lists differ for x\n  \
             left: [1, 2]\n \
             right: [1, 3]\n\
             note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
        ),
        failed(
            sample,
            "fails_multiline",
            "\n\
             thread 'fails_multiline' (1316143) panicked at crates/fe-runlog/tests/sample.rs:26:5:\n\
             assertion `left == right` failed\n  \
             left: first line\n\
             second line\n \
             right: first line\n\
             second line\n",
        ),
        failed(
            sample,
            "fails_ne",
            "\n\
             thread 'fails_ne' (1316144) panicked at crates/fe-runlog/tests/sample.rs:12:5:\n\
             assertion `left != right` failed\n  \
             left: 2\n \
             right: 2\n",
        ),
        failed(
            sample,
            "panics_plainly",
            "\n\
             thread 'panics_plainly' (1316146) panicked at crates/fe-runlog/tests/sample.rs:31:5:\n\
             not an assertion\n",
        ),
        planned(doc, 2),
        passed(doc, "crates/fe-runlog/src/lib.rs - (line 3)"),
        failed(
            doc,
            "crates/fe-runlog/src/lib.rs - (line 7)",
            "Test executable failed (exit status: 101).\n\
             \n\
             stderr:\n\
             \n\
             thread 'main' (1316188) panicked at /tmp/rustdoctestqplVvj/doctest_bundle_2024.rs:14:1:\n\
             assertion `left == right` failed: doc maths\n  \
             left: 2\n \
             right: 3\n\
             note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
        ),
        planned(doc, 1),
        ignored(doc, "crates/fe-runlog/src/lib.rs - (line 11)"),
    ];
    assert_eq!(events, expected);
}

#[test]
fn failure_output_attaches_to_its_test() {
    let mut parser = LibtestParser::new();
    let mut events = Vec::new();
    for line in [
        "running 3 tests",
        "test a::first ... FAILED",
        "test a::second ... FAILED",
        "test a::third ... ok",
        "",
        "failures:",
        "",
        "---- a::second stdout ----",
        "second's output",
        "",
        "---- a::first stdout ----",
        "first's output",
        "  with a line that looks like nothing in particular",
        "",
    ] {
        events.extend(parser.feed_line(line));
    }
    // a::first's block hasn't ended yet: its output may go on.
    assert_eq!(
        events,
        vec![
            planned("", 3),
            passed("", "a::third"),
            failed("", "a::second", "second's output\n"),
        ]
    );

    let mut rest = Vec::new();
    for line in [
        "",
        "failures:",
        "    a::first",
        "    a::second",
        "",
        "test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s",
    ] {
        rest.extend(parser.feed_line(line));
    }
    assert_eq!(
        rest,
        vec![failed(
            "",
            "a::first",
            "first's output\n  with a line that looks like nothing in particular\n"
        )]
    );
    assert_eq!(parser.finish(), vec![]);
}

#[test]
fn a_failure_without_output_is_reported_at_the_result() {
    let events = LibtestParser::new().parse_all(
        "running 1 test\n\
         test quiet ... FAILED\n\
         \n\
         failures:\n    \
         quiet\n\
         \n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n",
    );
    assert_eq!(events, vec![planned("", 1), failed("", "quiet", "")]);
}

#[test]
fn doc_tests_get_their_own_binary() {
    let events = LibtestParser::new().parse_all(MIXED);
    let binaries = |name: &str| -> Vec<&str> {
        events
            .iter()
            .filter(|event| event.id.name == name)
            .map(|event| event.id.binary.as_str())
            .collect()
    };
    assert_eq!(
        binaries("crates/fe-runlog/src/lib.rs - (line 3)"),
        ["Doc-tests fe_runlog"]
    );
    assert_eq!(binaries("passes"), ["sample-211b8a933b66638e"]);
    // Every doc test is in the doc-tests binary, and nothing else is.
    for event in &events {
        assert_eq!(
            event.id.binary == "Doc-tests fe_runlog",
            event.id.name.is_empty() && matches!(event.kind, TestEventKind::Planned(1 | 2))
                || event.id.name.starts_with("crates/fe-runlog/src/lib.rs - "),
            "{event:?}"
        );
    }
}

#[test]
fn uncaptured_output_and_modes() {
    let events = LibtestParser::new().parse_all(
        "     Running tests/a.rs (target/debug/deps/a-0123456789abcdef)\n\
         running 3 tests\n\
         test loud ... hello from the test\n\
         ok\n\
         test panicky - should panic ... ok\n\
         test timed ... ok <0.250s>\n",
    );
    assert_eq!(
        events,
        vec![
            planned(A, 3),
            event(A, "loud", TestEventKind::Started),
            passed(A, "loud"),
            passed(A, "panicky"),
            event(A, "timed", TestEventKind::Passed { secs: Some(0.25) }),
        ]
    );
}

#[test]
fn coloured_cargo_lines_are_read() {
    let events = LibtestParser::new().parse_all(
        "\x1b[1m\x1b[92m     Running\x1b[0m unittests src/lib.rs (target/debug/deps/x-0123456789abcdef)\r\n\
         running 1 test\r\n\
         test t ... \x1b[32mok\x1b[0m\r\n",
    );
    let x = "x-0123456789abcdef";
    assert_eq!(events, vec![planned(x, 1), passed(x, "t")]);
}

/// Two packages' `tests/common.rs`: one artifact stem, one test name.
const SAME_STEM: &str = "     Running tests/common.rs (target/debug/deps/common-1111111111111111)

running 1 test
test shared ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

     Running tests/common.rs (target/debug/deps/common-2222222222222222)

running 1 test
test shared ... FAILED

failures:

---- shared stdout ----
the second package's

failures:
    shared

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
";

#[test]
fn binaries_with_one_stem_stay_apart() {
    let (one, two) = ("common-1111111111111111", "common-2222222222222222");
    assert_eq!(
        LibtestParser::new().parse_all(SAME_STEM),
        vec![
            planned(one, 1),
            passed(one, "shared"),
            planned(two, 1),
            failed(two, "shared", "the second package's\n"),
        ]
    );
}

/// libtest's report of the failed tests `blocks`, each with its output,
/// after their results.
fn report(blocks: &[(&str, &str)]) -> String {
    let mut text = format!("running {} tests\n", blocks.len() + 1);
    text.push_str("test fine ... ok\n");
    for (name, _) in blocks {
        text.push_str(&format!("test {name} ... FAILED\n"));
    }
    text.push_str("\nfailures:\n\n");
    for (name, output) in blocks {
        text.push_str(&format!("---- {name} stdout ----\n{output}\n"));
    }
    text.push_str("\nfailures:\n");
    for (name, _) in blocks {
        text.push_str(&format!("    {name}\n"));
    }
    text.push_str(
        "\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n",
    );
    text
}

/// The failures a report of `blocks` is read as.
fn failures_of(blocks: &[(&str, &str)]) -> Vec<(String, String)> {
    LibtestParser::new()
        .parse_all(&report(blocks))
        .into_iter()
        .filter_map(|event| match event.kind {
            TestEventKind::Failed { output } => Some((event.id.name, output)),
            _ => None,
        })
        .collect()
}

/// Each of `printed`, printed by a failing test before its panic, stays in
/// that test's output, whether or not another test's block follows.
fn assert_kept(printed: &[&str]) {
    for printed in printed {
        let output = format!("before\n{printed}\nthread 'a' panicked at a.rs:1:1:\nafter\n");
        for blocks in [
            vec![("a", output.as_str())],
            vec![("a", output.as_str()), ("b", "b's\n")],
        ] {
            let expected: Vec<(String, String)> = blocks
                .iter()
                .map(|(name, output)| (name.to_string(), output.to_string()))
                .collect();
            assert_eq!(failures_of(&blocks), expected, "{printed:?}");
        }
    }
}

#[test]
fn captured_summary_text_does_not_end_a_block() {
    assert_kept(&[
        "failures:",
        "\nfailures:",
        "successes:",
        "\nsuccesses:\n    fine\n",
        "failures (time limit exceeded):",
        "test result: FAILED. 0 passed; 1 failed; 0 ignored;",
        "\ntest result: ok. 1 passed; 0 failed; 0 ignored;",
        // A list that names a test, but not one that failed here, as a
        // child process's report would.
        "\nfailures:\n    child\n\ntest result: FAILED. 0 passed; 1 failed;",
        "\nfailures:\n\ntest result: FAILED. 0 passed; 1 failed;",
        // Every name, but libtest's next line doesn't follow.
        "\nfailures:\n    a\n    b\nand more",
        "\nfailures:\n    a\n    b\n\nand more",
    ]);
}

#[test]
fn captured_block_headers_do_not_end_a_block() {
    assert_kept(&[
        // Its own, a test that passed, and a test there isn't.
        "---- a stdout ----",
        "\n---- fine stdout ----",
        "\n---- nobody stdout ----",
    ]);
}

#[test]
fn captured_cargo_status_does_not_end_a_block() {
    assert_kept(&[
        "     Running `target/debug/tool`",
        "     Running tests/x.rs (target/debug/deps/x-0123456789abcdef)\n\nrunning 1 test",
        "   Doc-tests x",
        "test b ... ok",
    ]);
}

#[test]
fn passing_tests_blocks_end_at_their_own_list() {
    let events = LibtestParser::new().parse_all(
        "running 2 tests\n\
         test loud ... ok\n\
         test broken ... FAILED\n\
         \n\
         successes:\n\
         \n\
         ---- loud stdout ----\n\
         \n\
         failures:\n    \
         broken\n\
         \n\
         no newline\n\
         \n\
         successes:\n    \
         loud\n\
         \n\
         failures:\n\
         \n\
         ---- broken stdout ----\n\
         its output\n\
         \n\
         \n\
         failures:\n    \
         broken\n\
         \n\
         test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n",
    );
    assert_eq!(
        events,
        vec![
            planned("", 2),
            passed("", "loud"),
            failed("", "broken", "its output\n"),
        ]
    );
}

#[test]
fn a_block_cut_off_keeps_what_was_read() {
    let start = "running 1 test\ntest a ... FAILED\n\nfailures:\n\n---- a stdout ----\nout\n";
    for (rest, output) in [
        ("failures:\n", "out\nfailures:\n"),
        // The whole list was read: only the result line is missing.
        ("\nfailures:\n    a\n\n", "out\n"),
    ] {
        let events = LibtestParser::new().parse_all(&format!("{start}{rest}"));
        assert_eq!(events, vec![planned("", 1), failed("", "a", output)]);
    }
}

#[test]
fn a_no_run_doc_test_gets_its_output() {
    let name = "src/lib.rs - f (line 3)";
    let events = LibtestParser::new().parse_all(&format!(
        "running 1 test\ntest {name} - compile ... FAILED\n\nfailures:\n\n\
         ---- {name} stdout ----\nerror[E0425]\n\nfailures:\n    {name}\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"
    ));
    assert_eq!(
        events,
        vec![planned("", 1), failed("", name, "error[E0425]\n")]
    );
}

#[test]
fn an_uncaptured_failed_assertion_keeps_its_output() {
    // As `--nocapture --test-threads=1` writes it, stdout and stderr one
    // pipe.
    let mut parser = LibtestParser::new();
    let mut events = Vec::new();
    for line in [
        "running 2 tests",
        "test adds ... adding",
        "ok",
        "failures:",
        "",
        "thread 'adds' (7) panicked at src/lib.rs:7:5:",
        "assertion `left == right` failed",
        "  left: 1",
        " right: 2",
        "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
        "FAILED",
    ] {
        events.extend(parser.feed_line(line));
    }
    // The test may go on printing: the next line of libtest's says.
    assert_eq!(
        events,
        vec![planned("", 2), event("", "adds", TestEventKind::Started),]
    );

    let output = "adding\n\
                  ok\n\
                  failures:\n\
                  \n\
                  thread 'adds' (7) panicked at src/lib.rs:7:5:\n\
                  assertion `left == right` failed\n  \
                  left: 1\n \
                  right: 2\n\
                  note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
    assert_eq!(
        parser.feed_line("test next ... ok"),
        vec![failed("", "adds", output), passed("", "next")]
    );
    // The closing list doesn't report it again.
    assert_eq!(
        parser.parse_all(
            "\nfailures:\n\nfailures:\n    adds\n\n\
             test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"
        ),
        vec![]
    );
    assert_eq!(
        Assertion::parse(output).map(|assertion| assertion.left),
        Some("1".to_owned())
    );
}

#[test]
fn an_uncaptured_result_without_a_newline_before_it() {
    // `print!` leaves libtest's result on the output's last line, before the
    // next test or the closing lists.
    let events = LibtestParser::new().parse_all(
        "     Running tests/a.rs (target/debug/deps/a-0123456789abcdef)\n\
         running 3 tests\n\
         test first ... partFAILED\n\
         test second ... one\n     \
         Running `target/debug/tool`\n\
         running 1 test\n\
         test inner ... ok\n\
         two ok\n\
         test third ... three\n\
         threeFAILED\n\
         \n\
         failures:\n",
    );
    let started = |name| event(A, name, TestEventKind::Started);
    assert_eq!(
        events,
        vec![
            planned(A, 3),
            started("first"),
            failed(A, "first", "part\n"),
            started("second"),
            passed(A, "second"),
            started("third"),
            failed(A, "third", "three\nthree\n"),
        ]
    );
}

#[test]
fn an_uncaptured_test_whose_binary_ends_has_no_result() {
    let events = LibtestParser::new().parse_all(
        "running 1 test\n\
         test crashes ... about to\n\
         error: test failed, to rerun pass `--lib`\n     \
         Running tests/a.rs (target/debug/deps/a-0123456789abcdef)\n\
         running 1 test\n\
         test fine ... ok\n",
    );
    assert_eq!(
        events,
        vec![
            planned("", 1),
            event("", "crashes", TestEventKind::Started),
            planned(A, 1),
            passed(A, "fine"),
        ]
    );
}

#[test]
fn an_uncaptured_failure_keeps_the_next_block_apart() {
    // `--nocapture` still writes blocks for what libtest itself says of a
    // `should_panic` test: one whose failure was already given ends the
    // block before it.
    let events = LibtestParser::new().parse_all(
        "running 2 tests\n\
         test quiet - should panic ... FAILED\n\
         test loud - should panic ... printedFAILED\n\
         \n\
         failures:\n\
         \n\
         ---- quiet stdout ----\n\
         note: test did not panic as expected at a.rs:1:1\n\
         ---- loud stdout ----\n\
         note: test did not panic as expected at a.rs:9:1\n\
         \n\
         failures:\n    \
         loud\n    \
         quiet\n\
         \n\
         test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out\n",
    );
    assert_eq!(
        events,
        vec![
            planned("", 2),
            event("", "loud", TestEventKind::Started),
            failed("", "loud", "printed\n"),
            failed(
                "",
                "quiet",
                "note: test did not panic as expected at a.rs:1:1\n"
            ),
        ]
    );
}
