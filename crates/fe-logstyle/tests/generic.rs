//! The generic pass, the long-line cap and slices, char-start snapping, the
//! frame budget with the row cache, and generic detection.

use std::time::Duration;

use fe_logstyle::{
    Budget, CAP, Entry, FRAME_BUDGET, Head, Level, LineFacts, LineStyler, RowKey, SLICE_MARGIN,
    Span, StyleCache, Styler, detect, floor_char_start, names, sample_lines, slice_window,
};

fn style(styler: &Styler, line: &[u8]) -> (Vec<Span>, LineFacts) {
    let mut out = Vec::new();
    let facts = styler.style(line, &mut out);
    (out, facts)
}

/// Each span as its text and name.
fn tokens(line: &str) -> Vec<(String, &'static str)> {
    let (spans, _) = style(&Styler::Generic, line.as_bytes());
    spans
        .iter()
        .map(|s| {
            (
                line[s.range.start as usize..s.range.end as usize].to_owned(),
                s.name,
            )
        })
        .collect()
}

fn named(line: &str, name: &str) -> Vec<String> {
    tokens(line)
        .into_iter()
        .filter(|(_, n)| *n == name)
        .map(|(text, _)| text)
        .collect()
}

#[test]
fn timestamps_of_each_shape() {
    for ts in [
        "2024-03-05T14:22:01Z",
        "2024-03-05T14:22:01.123456+02:00",
        "2024-03-05 14:22:01,123",
        "2024-03-05 14:22:01-0500",
        "Mar  5 14:22:01",
        "Dec 25 01:02:03",
        "05/Mar/2024:14:22:01 +0000",
        "1709648521",
        "1709648521.250",
        "1709648521250",
    ] {
        let line = format!("{ts} host started");
        assert_eq!(named(&line, names::TIMESTAMP), [ts], "{line}");
    }
    // Not 10 or 13 digits starting with 1: a number.
    assert_eq!(named("id 12345678901 done", names::NUMBER), ["12345678901"]);
}

#[test]
fn level_words_in_any_case() {
    for (word, level) in [
        ("trace", Level::Trace),
        ("DEBUG", Level::Debug),
        ("Info", Level::Info),
        ("notice", Level::Info),
        ("warn", Level::Warning),
        ("WARNING", Level::Warning),
        ("error", Level::Error),
        ("ERR", Level::Error),
        ("severe", Level::Error),
        ("fatal", Level::Fatal),
        ("crit", Level::Fatal),
        ("CRITICAL", Level::Fatal),
        ("panic", Level::Fatal),
    ] {
        let line = format!("[{word}] something happened");
        let (_, facts) = style(&Styler::Generic, line.as_bytes());
        assert_eq!(facts.level, Some(level), "{line}");
        assert_eq!(named(&line, level.name()), [word], "{line}");
    }
    // Whole words only.
    assert!(tokens("errors informed debugger").is_empty());
}

#[test]
fn only_an_early_first_level_word_sets_the_level() {
    let line = "2024-03-05 14:22:01 INFO request failed with error";
    let (_, facts) = style(&Styler::Generic, line.as_bytes());
    assert_eq!(facts.level, Some(Level::Info));
    assert_eq!(named(line, names::LEVEL_ERROR), ["error"]);

    let late = format!("{} error", "x".repeat(70));
    let (spans, facts) = style(&Styler::Generic, late.as_bytes());
    assert_eq!(facts.level, None);
    assert_eq!(spans.len(), 1, "still coloured");
}

#[test]
fn ids_addresses_strings_and_numbers() {
    let line = concat!(
        "req 123e4567-e89b-12d3-a456-426614174000 from 10.0.0.12:8080 ",
        "and fe80::1ff:fe23:4567:890a to https://example.com/a/b?c=d, ",
        "full 2001:0db8:0000:0000:0000:ff00:0042:8329 ",
        r#"said "a \"quoted\" word" and 'single' at /var/log/app.log "#,
        "ptr 0x7ffd1234 took 12.5 ms, don't count"
    );
    assert_eq!(
        tokens(line),
        [
            ("123e4567-e89b-12d3-a456-426614174000", names::ID),
            ("10.0.0.12:8080", names::ADDRESS),
            ("fe80::1ff:fe23:4567:890a", names::ADDRESS),
            ("https://example.com/a/b?c=d", names::ADDRESS),
            ("2001:0db8:0000:0000:0000:ff00:0042:8329", names::ADDRESS),
            (r#""a \"quoted\" word""#, names::STRING),
            ("'single'", names::STRING),
            ("/var/log/app.log", names::ADDRESS),
            ("0x7ffd1234", names::ID),
            ("12.5", names::NUMBER),
        ]
        .map(|(text, name)| (text.to_owned(), name))
    );
}

#[test]
fn a_path_needs_two_segments_and_no_word_before() {
    assert_eq!(named("open /etc/hosts now", names::ADDRESS), ["/etc/hosts"]);
    assert_eq!(
        named("open ~/a/b and ./c/d", names::ADDRESS),
        ["~/a/b", "./c/d"]
    );
    assert!(named("open /tmp and a/b/c", names::ADDRESS).is_empty());
}

#[test]
fn heads() {
    for (line, head) in [
        ("2024-03-05T14:22:01Z started", Head::Start),
        ("[2024-03-05 14:22:01] started", Head::Start),
        ("Mar  5 14:22:01 host sshd[1]: ok", Head::Start),
        ("\tat com.example.Foo(Foo.java:12)", Head::Continuation),
        ("   ", Head::Continuation),
        ("", Head::Continuation),
        ("Caused by: java.io.IOException", Head::Unknown),
        ("ok at 2024-03-05T14:22:01Z", Head::Unknown),
    ] {
        assert_eq!(
            style(&Styler::Generic, line.as_bytes()).1.head,
            head,
            "{line:?}"
        );
    }
}

/// A token-dense line of at least `len` bytes: numbers, timestamps, levels,
/// addresses and strings back to back.
fn token_dense(len: usize) -> Vec<u8> {
    let unit = b"2024-03-05T14:22:01Z WARN 10.0.0.1:80 \"s\" 42 0x1f /a/b ";
    unit.iter().copied().cycle().take(len).collect()
}

/// Checks the spans are in bounds, sorted, apart, and start and end on char
/// starts, as lossy decoding splits `line`.
fn assert_well_formed(line: &[u8], spans: &[Span]) {
    let mut starts = vec![false; line.len() + 1];
    let mut at = 0;
    for chunk in line.utf8_chunks() {
        for c in chunk.valid().chars() {
            starts[at] = true;
            at += c.len_utf8();
        }
        if !chunk.invalid().is_empty() {
            starts[at] = true;
            at += chunk.invalid().len();
        }
    }
    starts[line.len()] = true;
    let mut last_end = 0;
    for span in spans {
        let (start, end) = (span.range.start as usize, span.range.end as usize);
        assert!(
            last_end <= start && start < end && end <= line.len(),
            "{spans:?}"
        );
        assert!(
            starts[start] && starts[end],
            "{span:?} splits a char in {line:?}"
        );
        last_end = end;
    }
}

#[test]
fn spans_are_on_char_starts_for_invalid_utf8() {
    let lines: &[&[u8]] = &[
        b"2024-03-05T14:22:01Z ERROR caf\xC3\xA9 \"\xE2\x82\" 42",
        b"\"\\\xC3\xA9\" 42 \xF0\x9F\x98 'x\xE2' 10.0.0.1",
        b"\x80\x81 \xC0\xAF 12 \xED\xA0\x80 0x1f /a/\xFF/b",
        b"http://example.com/\xE2\x82\xAC\xE2\x82 ok 'a\\\xE2\x82\xAC'",
        b"{\"k\":\"\xE2\x82\",\"level\":\"warn\",\"n\":1}",
        b"a=\xE2\x82 b=\"\xC3\" c=3 msg=\xFF",
    ];
    for line in lines {
        for styler in [Styler::Generic, Styler::JsonLines, Styler::Logfmt] {
            let (spans, _) = style(&styler, line);
            assert_well_formed(line, &spans);
        }
    }
    // Every byte offset of a messy line, against the reference.
    let messy: &[u8] = b"a\xC3\xA9\xE2\x82\xAC\xF0\x9F\x98\x80\xE2\x82x\x80\xC3";
    let mut starts = Vec::new();
    let mut at = 0;
    for chunk in messy.utf8_chunks() {
        for c in chunk.valid().chars() {
            starts.push(at);
            at += c.len_utf8();
        }
        if !chunk.invalid().is_empty() {
            starts.push(at);
            at += chunk.invalid().len();
        }
    }
    for ix in 0..=messy.len() {
        let floor = starts.iter().copied().rfind(|s| *s <= ix).unwrap_or(0);
        let floor = if ix == messy.len() { ix } else { floor };
        assert_eq!(floor_char_start(messy, ix), floor, "{ix}");
    }
}

#[test]
fn a_cut_multibyte_window_still_lands_on_char_starts() {
    let line = "é".repeat(CAP).into_bytes();
    let window = &line[1..1 + 2 * SLICE_MARGIN + 3];
    let mut spans = Vec::new();
    Styler::Generic.style_slice(window, &mut spans);
    assert_well_formed(window, &spans);
}

#[test]
fn a_long_line_gets_the_generic_pass_only() {
    let mut line = br#"{"level":"error","msg":"x","n":1,"pad":""#.to_vec();
    line.extend(std::iter::repeat_n(b'a', CAP));
    line.extend(br#""}"#);
    let (spans, facts) = style(&Styler::JsonLines, &line);
    assert!(
        spans.iter().all(|s| s.name != names::KEY),
        "no JSON keys past the cap"
    );
    assert_eq!(spans[0].name, names::STRING, "the generic pass's string");
    assert_eq!(facts.level, None, "no level key read");
    assert_eq!(facts.head, Head::Unknown);

    let short = br#"{"level":"error","n":1}"#;
    let (spans, _) = style(&Styler::JsonLines, short);
    assert!(spans.iter().any(|s| s.name == names::KEY));
}

#[test]
fn a_long_row_is_styled_over_its_slice_and_margin() {
    let line = token_dense(64 * 1024);
    let slice = 30_000u64..30_000 + CAP as u64;
    let window = slice_window(line.len() as u64, slice.clone());
    assert_eq!(
        window,
        slice.start - SLICE_MARGIN as u64..slice.end + SLICE_MARGIN as u64
    );
    let bytes = &line[window.start as usize..window.end as usize];
    let mut spans = Vec::new();
    Styler::JsonLines.style_slice(bytes, &mut spans);
    assert_well_formed(bytes, &spans);
    assert!(spans.len() > 1000);
    assert!(spans.iter().any(|s| s.name == names::TIMESTAMP));

    // At the row's edges the window stops at the row.
    assert_eq!(slice_window(10_000, 0..CAP as u64), 0..CAP as u64 + 256);
    assert_eq!(slice_window(10_000, 9_000..10_000), 8_744..10_000);

    let facts = Styler::Generic.long_row_facts(&line[..SLICE_MARGIN]);
    assert_eq!(facts.level, Some(Level::Warning));
    assert_eq!(facts.head, Head::Start);
}

/// Lines of `len` bytes in shapes that would make a careless pass
/// quadratic: URLs cut by unmatched closers, unterminated quotes, escapes.
fn hostile(len: usize) -> Vec<(&'static str, Vec<u8>)> {
    let cycled = |unit: &[u8]| unit.iter().copied().cycle().take(len).collect::<Vec<u8>>();
    let mut quote_first = b"\"".to_vec();
    quote_first.extend(token_dense(len - 1));
    vec![
        ("token-dense", token_dense(len)),
        ("http://a)", cycled(b"http://a)")),
        ("http://a(", cycled(b"http://a(")),
        ("http://\"", cycled(b"x\"http://a\"")),
        ("quote first", quote_first),
        ("lone quotes", cycled(b"x \"1 2 3 ")),
        ("single quotes", cycled(b"x 'a 1 ")),
        ("backslashes", cycled(b"\"\\\\\\\\ 1 ")),
        ("colons", cycled(b"a:b::c:1:2 ")),
        ("slashes", cycled(b"/a/b/c/d/e/")),
        ("scheme run, to a space", bodyless_scheme(len, b":// ")),
        ("scheme run, to the end", bodyless_scheme(len, b"://")),
        ("scheme run, to a closer", bodyless_scheme(len, b"://)")),
        ("short bodyless schemes", cycled(b"x.y.z://) ")),
        ("scheme bytes and numbers", cycled(b"a.1.")),
        ("scheme bytes, hyphens", cycled(b"a-1-")),
        ("escaped double quotes", cycled(b"\\\" 1 ")),
        ("escaped single quotes", cycled(b"\\' 1 ")),
    ]
}

/// A line of `len` bytes that is one long scheme, `a.a.a.…`, ending in
/// `tail` with no URL after it.
fn bodyless_scheme(len: usize, tail: &[u8]) -> Vec<u8> {
    let mut line = b"a.".repeat((len - tail.len()) / 2);
    line.extend(tail);
    line
}

/// The fastest of five runs of `f`.
fn fastest(mut f: impl FnMut()) -> Duration {
    (0..5)
        .map(|_| {
            let start = std::time::Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn a_64_kib_line_styles_under_2_ms_in_release() {
    let line = token_dense(64 * 1024);
    let mut spans = Vec::new();
    Styler::Generic.style(&line, &mut spans);
    assert_well_formed(&line, &spans);
    assert!(spans.len() > 8_000);

    for (shape, line) in hostile(64 * 1024) {
        let mut spans = Vec::new();
        let whole = fastest(|| {
            spans.clear();
            Styler::Generic.style(&line, &mut spans);
        });
        assert_well_formed(&line, &spans);
        if cfg!(not(debug_assertions)) {
            assert!(whole < Duration::from_millis(2), "{shape}: {whole:?}");
        }
        // A slice in the middle, and the row's last slice.
        let len = line.len() as u64;
        for slice in [16_384..16_384 + CAP as u64, len - CAP as u64..len] {
            let window = slice_window(len, slice.clone());
            let bytes = &line[window.start as usize..window.end as usize];
            let time = fastest(|| {
                spans.clear();
                Styler::Generic.style_slice(bytes, &mut spans);
            });
            assert_well_formed(bytes, &spans);
            if cfg!(not(debug_assertions)) {
                assert!(
                    time < Duration::from_millis(2),
                    "{shape} {slice:?}: {time:?}"
                );
            }
        }
    }
}

#[test]
fn styling_cost_grows_linearly_with_the_line() {
    let quarter: Vec<_> = hostile(16 * 1024);
    for ((shape, short), (_, long)) in quarter.iter().zip(hostile(64 * 1024)) {
        let mut spans = Vec::new();
        let short_time = fastest(|| {
            spans.clear();
            Styler::Generic.style(short, &mut spans);
        });
        let long_time = fastest(|| {
            spans.clear();
            Styler::Generic.style(&long, &mut spans);
        });
        // Four times the bytes: about four times the time, where a
        // quadratic pass takes sixteen.
        let floor = Duration::from_micros(50);
        assert!(
            long_time <= short_time.max(floor) * 10,
            "{shape}: 16 KiB {short_time:?}, 64 KiB {long_time:?}"
        );
    }
}

/// 60 token-dense rows of 64 KiB, each drawn over an 8 KiB slice, styled
/// frame by frame through the cache with the frame budget.
#[test]
fn a_budgeted_frame_stops_at_2_ms_and_the_next_resumes() {
    let rows: Vec<Vec<u8>> = (0..60)
        .map(|n| {
            let mut row = token_dense(64 * 1024);
            row[0] = b'0' + n as u8 % 10;
            row
        })
        .collect();
    let slice = 16_384u64..16_384 + CAP as u64;
    let window = slice_window(64 * 1024, slice.clone());
    let key = |row: usize| RowKey {
        snapshot: 7,
        row: row as u64,
        slice: slice.clone(),
    };
    let styler = Styler::Generic;
    let mut cache = StyleCache::new();
    let mut styled_at = vec![None; rows.len()];
    let mut frame = 0;
    while styled_at.iter().any(Option::is_none) {
        assert!(frame < 1000, "styling never finished");
        let mut budget = Budget::frame();
        for (ix, row) in rows.iter().enumerate() {
            let cached = cache.get(&key(ix)).is_some();
            let spent_before = budget.spent();
            let bytes = &row[window.start as usize..window.end as usize];
            let styled = cache.style(key(ix), &mut budget, |out| {
                styler.style_slice(bytes, out);
                styler.long_row_facts(row)
            });
            match styled {
                Some(_) if !cached => {
                    // Started only while the budget had time left.
                    assert!(spent_before < FRAME_BUDGET, "frame {frame} row {ix}");
                    assert_eq!(styled_at[ix], None);
                    styled_at[ix] = Some(frame);
                }
                Some(_) => assert!(styled_at[ix].is_some_and(|f| f < frame)),
                None => assert!(budget.is_spent()),
            }
        }
        assert!(
            budget.deferred() == styled_at.iter().any(Option::is_none),
            "a frame asks for another exactly when rows are left"
        );
        frame += 1;
    }
    // Each frame resumed where the last stopped: rows were styled in order,
    // each once, and every frame styled at least one.
    let frames: Vec<usize> = styled_at.into_iter().map(Option::unwrap).collect();
    assert!(frames.is_sorted(), "{frames:?}");
    assert!((0..frame).all(|f| frames.contains(&f)), "{frames:?}");
    assert_eq!(cache.len(), 60);
    if cfg!(not(debug_assertions)) {
        assert!(frame > 1, "60 slices take more than one 2 ms frame");
    }
}

#[test]
fn a_new_snapshot_drops_the_cached_rows() {
    let mut cache = StyleCache::new();
    let mut budget = Budget::new(Duration::from_secs(1));
    let key = |snapshot| RowKey {
        snapshot,
        row: 0,
        slice: 0..5,
    };
    let row = cache
        .style(key(1), &mut budget, |out| {
            Styler::Generic.style(b"ERROR", out)
        })
        .unwrap();
    assert_eq!(row.facts.level, Some(Level::Error));
    assert!(cache.get(&key(1)).is_some());
    cache.style(key(2), &mut budget, |out| {
        Styler::Generic.style(b"INFO", out)
    });
    assert_eq!(cache.get(&key(1)), None);
    assert_eq!(cache.len(), 1);
}

#[test]
fn a_spent_budget_refuses_work() {
    let mut budget = Budget::new(Duration::ZERO);
    assert_eq!(budget.run(|| 1), None);
    assert!(budget.deferred());
}

#[test]
fn generic_detection_needs_entry_by_name() {
    let text = b"Mar  5 14:22:01 host sshd[1]: started\nMar  5 14:22:02 host sshd[1]: ok\n";
    let lines = sample_lines(text, true);
    assert_eq!(lines.len(), 2);
    assert_eq!(detect(&lines, Entry::ByName), Some(Styler::Generic));
    assert_eq!(detect(&lines, Entry::ByContent), None);
    assert_eq!(detect(&[], Entry::ByName), Some(Styler::Generic));
    assert_eq!(detect(&[], Entry::ByContent), None);
}

#[test]
fn the_sample_is_byte_bounded() {
    // A newline-free text past the sample yields no lines.
    let one_line = vec![b'x'; 2 << 20];
    assert!(sample_lines(&one_line, true).is_empty());
    // A last piece with no newline counts only at the text's end.
    assert_eq!(sample_lines(b"a\r\n\n  \nb", false), [b"a" as &[u8]]);
    assert_eq!(sample_lines(b"a\r\n\n  \nb", true), [b"a" as &[u8], b"b"]);
    // At most 1000 lines, each cut to the cap.
    let many = "x\n".repeat(1500);
    assert_eq!(sample_lines(many.as_bytes(), true).len(), 1000);
    let mut long = vec![b'y'; CAP * 2];
    long.push(b'\n');
    assert_eq!(sample_lines(&long, true)[0].len(), CAP);
}

#[test]
fn urls_end_by_the_terminals_rule() {
    for (line, url) in [
        (
            "see https://en.wikipedia.org/wiki/Rust_(language) now",
            "https://en.wikipedia.org/wiki/Rust_(language)",
        ),
        ("at https://[::1]:8080/x ok", "https://[::1]:8080/x"),
        ("go to https://example.com/a! now", "https://example.com/a"),
        ("is it https://example.com/b? yes", "https://example.com/b"),
        ("(see https://example.com/c) then", "https://example.com/c"),
        ("x https://example.com/d)e", "https://example.com/d"),
        ("`https://example.com/e` done", "https://example.com/e"),
        (
            "a https://example.com/f?q=1&r=(2), b",
            "https://example.com/f?q=1&r=(2)",
        ),
    ] {
        assert_eq!(named(line, names::ADDRESS), [url], "{line}");
    }
    // Text after an unmatched closer is styled on its own.
    assert_eq!(
        tokens("https://example.com/a]x 7"),
        [
            ("https://example.com/a".to_owned(), names::ADDRESS),
            ("7".to_owned(), names::NUMBER)
        ]
    );
}

#[test]
fn a_scheme_with_no_url_after_it_keeps_its_tokens() {
    let line = "x.ERROR.4:// then see.1.2://) and chrome-extension://abc/x";
    assert_eq!(
        tokens(line),
        [
            ("ERROR", names::LEVEL_ERROR),
            ("4", names::NUMBER),
            ("1.2", names::NUMBER),
            ("chrome-extension://abc/x", names::ADDRESS),
        ]
        .map(|(text, name)| (text.to_owned(), name))
    );
    let (_, facts) = style(&Styler::Generic, line.as_bytes());
    assert_eq!(facts.level, Some(Level::Error));
}

#[test]
fn every_ipv6_form_is_one_address() {
    for addr in [
        "::",
        "::1",
        "1::",
        "1:2:3:4:5:6:7::",
        "::1:2:3:4:5:6:7",
        "1:2:3::4:5:6",
        "2001:db8::8a2e:370:7334",
        "fe80::1ff:fe23:4567:890a",
        "2001:0db8:0000:0000:0000:ff00:0042:8329",
        "::ffff:192.0.2.1",
        "64:ff9b::192.0.2.33",
        "1:2:3:4:5:6:192.0.2.1",
    ] {
        let line = format!("addr {addr} ok");
        assert_eq!(tokens(&line), [(addr.to_owned(), names::ADDRESS)], "{line}");
    }
    for line in ["std::fmt::Display", "call Foo::new()", "at 12:34:56"] {
        assert!(named(line, names::ADDRESS).is_empty(), "{line}");
    }
}

/// A long row with a string from byte 0 past the first slice.
fn row_with_a_long_string() -> Vec<u8> {
    let mut row = b"\"ERROR ".to_vec();
    row.extend(std::iter::repeat_n(b'x', 9_000));
    row.extend(b"\" 42 WARN");
    row
}

#[test]
fn a_string_past_the_cut_keeps_its_colour_and_hides_its_words() {
    let row = row_with_a_long_string();
    let (whole, facts) = style(&Styler::Generic, &row);
    assert_eq!(whole[0].name, names::STRING);
    assert_eq!(facts.level, None, "the level word is inside the string");
    assert_eq!(Styler::Generic.long_row_facts(&row), facts);
    assert_eq!(
        Styler::JsonLines.long_row_facts(&row[..SLICE_MARGIN]),
        facts
    );

    let window = slice_window(row.len() as u64, 0..CAP as u64);
    let bytes = &row[window.start as usize..window.end as usize];
    let mut spans = Vec::new();
    Styler::Generic.style_slice(bytes, &mut spans);
    assert_eq!(
        spans,
        [Span {
            range: 0..bytes.len() as u32,
            name: names::STRING
        }]
    );

    // The window after the string, from its last bytes: the closing quote
    // reads as an opening one, a string to the window's end (nothing in the
    // window says otherwise).
    let tail = &row[row.len() - 20..];
    spans.clear();
    Styler::Generic.style_slice(tail, &mut spans);
    assert_eq!(spans.last().unwrap().name, names::STRING);
}

/// Rows with a quote that never closes, of each kind, and a level word
/// after it.
fn rows_with_an_unclosed_string() -> Vec<Vec<u8>> {
    [
        &b"\"ERROR "[..],
        b"x 'ERROR ",
        b"2024-03-05T14:22:01Z \"WARN ",
    ]
    .into_iter()
    .map(|open| {
        let mut row = open.to_vec();
        row.extend(std::iter::repeat_n(b'x', 9_000));
        row.extend(b" FATAL 42");
        row
    })
    .collect()
}

#[test]
fn an_unclosed_string_runs_to_the_end_everywhere() {
    for row in rows_with_an_unclosed_string() {
        let (whole, facts) = style(&Styler::Generic, &row);
        let quote = row.iter().position(|b| matches!(b, b'"' | b'\'')).unwrap();
        assert_eq!(
            whole.last().unwrap(),
            &Span {
                range: quote as u32..row.len() as u32,
                name: names::STRING
            },
            "{:?}",
            String::from_utf8_lossy(&row[..30])
        );
        assert_eq!(facts.level, None, "the level words are in the string");
        // The prefix agrees with the whole row, as given whole or cut.
        assert_eq!(Styler::Generic.long_row_facts(&row), facts);
        assert_eq!(Styler::Logfmt.long_row_facts(&row[..SLICE_MARGIN]), facts);
        // So does a slice from the row's start.
        let window = slice_window(row.len() as u64, 0..CAP as u64);
        let mut spans = Vec::new();
        Styler::Generic.style_slice(&row[..window.end as usize], &mut spans);
        assert_eq!(spans.last().unwrap().name, names::STRING);
        assert_eq!(spans.last().unwrap().range.end, window.end as u32);
    }
}

#[test]
fn long_row_facts_agree_with_the_whole_row() {
    for prefix in [
        "2024-03-05T14:22:01Z ERROR db: ",
        "[2024-03-05 14:22:01] warn 'quoted INFO' ",
        "\tat com.example.Foo(Foo.java:12) ",
        "msg=\"fatal later\" level ",
    ] {
        let mut row = prefix.as_bytes().to_vec();
        row.extend(token_dense(CAP + 100));
        let (_, whole) = style(&Styler::Generic, &row);
        assert_eq!(Styler::Generic.long_row_facts(&row), whole, "{prefix}");
    }
}

#[test]
fn a_detected_styler_is_prepared_off_the_ui_thread() {
    let lines = sample_lines(b"Mar  5 14:22:01 host sshd[1]: ok\n", true);
    let styler = std::thread::spawn(move || detect(&lines, Entry::ByName))
        .join()
        .unwrap()
        .unwrap();
    assert!(styler.is_prepared());
    Styler::Logfmt.prepare();
    assert!(Styler::Logfmt.is_prepared());
}
