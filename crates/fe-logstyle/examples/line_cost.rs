//! What styling a line costs, per layer and shape, and how a frame of 60
//! long rows spreads over 2 ms frames: the table in PERF.md's "Log styling".
//!
//! `cargo run --release -p fe-logstyle --example line_cost`

use std::hint::black_box;
use std::time::{Duration, Instant};

use fe_logstyle::{
    Budget, CAP, Entry, GENERIC_PATTERN, LineStyler, RowKey, Span, StyleCache, Styler, detect,
    sample_lines, slice_window,
};

const KIB_64: usize = 64 * 1024;

/// The fastest of `runs` timings of `f`.
fn best(runs: usize, mut f: impl FnMut()) -> Duration {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .expect("at least one run")
}

fn cycled(unit: &str, len: usize) -> Vec<u8> {
    unit.bytes().cycle().take(len).collect()
}

fn show(d: Duration) -> String {
    let us = d.as_secs_f64() * 1e6;
    if us >= 1000.0 {
        format!("{:.2} ms", us / 1000.0)
    } else if us >= 10.0 {
        format!("{us:.0} µs")
    } else {
        format!("{us:.2} µs")
    }
}

/// Styles `line` with `styler`: the best time and the span count.
fn styled(styler: &Styler, line: &[u8], runs: usize) -> (Duration, usize) {
    let mut out: Vec<Span> = Vec::new();
    let time = best(runs, || {
        out.clear();
        black_box(styler.style(black_box(line), &mut out));
    });
    (time, out.len())
}

fn row(what: &str, bytes: usize, (time, spans): (Duration, usize)) {
    println!("| {what} | {bytes} | {} | {spans} |", show(time));
}

fn main() {
    let typical = "2024-03-05T14:22:01.123Z INFO  [worker-3] com.example.api.Handler - \
        GET /api/v1/users/42 from 10.0.0.12:52344 took 12.5 ms status 200 \
        id 123e4567-e89b-12d3-a456-426614174000 agent \"curl/8.4.0\" in 0x7f";
    let dense = cycled(
        "2024-03-05T14:22:01Z WARN 10.0.0.1:80 \"s\" 42 0x1f /a/b ",
        KIB_64,
    );
    let densest = cycled("1 ", KIB_64);
    let prose = cycled(
        "The quick brown fox jumps over the lazy dog while the server keeps running. ",
        KIB_64,
    );
    let non_ascii = cycled(
        "Сервер запущен, ожидание соединений на порту 8080. 服务器已启动，等待连接。 ",
        KIB_64,
    );
    let json = r#"{"time":"2024-03-05T14:22:01.123Z","level":"info","logger":"app.http","msg":"request done","method":"GET","path":"/api/v1/users/42","status":200,"took_ms":12.5,"trace_id":"4bf92f3577b34da6"}"#;
    let mut json_8k = String::from(r#"{"time":"2024-03-05T14:22:01Z","level":"info""#);
    for n in 0.. {
        let field = format!(r#","k{n}":"value {n}","n{n}":{n}.5,"b{n}":true"#);
        if json_8k.len() + field.len() + 1 > CAP {
            break;
        }
        json_8k.push_str(&field);
    }
    json_8k.push('}');
    let logfmt = "time=2024-03-05T14:22:01.123Z level=info logger=app.http msg=\"request done\" \
        method=GET path=/api/v1/users/42 status=200 took=12.5ms trace_id=4bf92f3577b34da6 \
        caller=handler.go:88 remote=10.0.0.12:52344";
    let mut logfmt_8k = String::from(logfmt);
    while logfmt_8k.len() + 40 < CAP {
        logfmt_8k.push_str(" key=value n=42 s=\"quoted text\" ok=true");
    }

    // Cold: the first use in the process, before any timing below.
    let start = Instant::now();
    Styler::Generic.prepare();
    let compile = start.elapsed();
    let mut out = Vec::new();
    let start = Instant::now();
    Styler::Generic.style(typical.as_bytes(), &mut out);
    let first = start.elapsed();
    println!(
        "Cold: `Styler::prepare` (compiling the generic pass) {}; then the first typical line {}.",
        show(compile),
        show(first)
    );
    println!();

    println!("| Pass | Bytes | Fastest of 50 | Spans |");
    println!("|---|---|---|---|");
    let g = Styler::Generic;
    row(
        "Generic, typical line",
        typical.len(),
        styled(&g, typical.as_bytes(), 50),
    );
    row("Generic, token-dense", dense.len(), styled(&g, &dense, 50));
    row(
        "Generic, densest (`1 1 1 …`)",
        densest.len(),
        styled(&g, &densest, 50),
    );
    let urls = cycled("http://a)", KIB_64);
    row(
        "Generic, URLs cut by closers (`http://a)…`)",
        urls.len(),
        styled(&g, &urls, 50),
    );
    let mut scheme_run = b"a.".repeat((KIB_64 - 4) / 2);
    scheme_run.extend(b":// ");
    row(
        "Generic, one long scheme with no URL (`a.a.…:// `)",
        scheme_run.len(),
        styled(&g, &scheme_run, 50),
    );
    let scheme_numbers = cycled("a.1.", KIB_64);
    row(
        "Generic, scheme bytes and numbers (`a.1.…`)",
        scheme_numbers.len(),
        styled(&g, &scheme_numbers, 50),
    );
    let escaped_quotes = cycled("\\\" 1 ", KIB_64);
    row(
        "Generic, escaped quotes (`\\\" 1 …`)",
        escaped_quotes.len(),
        styled(&g, &escaped_quotes, 50),
    );
    row("Generic, prose", prose.len(), styled(&g, &prose, 50));
    row(
        "Generic, non-ASCII text",
        non_ascii.len(),
        styled(&g, &non_ascii, 50),
    );
    for slice in [4 * 1024, CAP] {
        let window = slice_window(KIB_64 as u64, 16_384..16_384 + slice as u64);
        let bytes = &dense[window.start as usize..window.end as usize];
        let mut out = Vec::new();
        let time = best(50, || {
            out.clear();
            g.style_slice(black_box(bytes), &mut out);
        });
        row(
            &format!(
                "Generic, the {} KiB slice of a token-dense row, with margins",
                slice / 1024
            ),
            bytes.len(),
            (time, out.len()),
        );
    }
    row(
        "JSON lines, typical line",
        json.len(),
        styled(&Styler::JsonLines, json.as_bytes(), 50),
    );
    row(
        "JSON lines, at the cap",
        json_8k.len(),
        styled(&Styler::JsonLines, json_8k.as_bytes(), 50),
    );
    row(
        "logfmt, typical line",
        logfmt.len(),
        styled(&Styler::Logfmt, logfmt.as_bytes(), 50),
    );
    row(
        "logfmt, at the cap",
        logfmt_8k.len(),
        styled(&Styler::Logfmt, logfmt_8k.as_bytes(), 50),
    );

    println!();
    println!("Comparisons, not used:");
    println!();
    println!("| Engine | Bytes | Fastest of 20 | Matches |");
    println!("|---|---|---|---|");
    let captures = regex::bytes::RegexBuilder::new(GENERIC_PATTERN)
        .unicode(false)
        .build()
        .expect("compiles");
    let kinds = |line: &[u8]| {
        captures
            .captures_iter(line)
            .map(|c| (1..=9).find(|g| c.get(*g).is_some()).unwrap_or(0))
            .sum::<usize>()
    };
    for (what, line) in [("token-dense", &dense), ("non-ASCII", &non_ascii)] {
        let count = captures.find_iter(line).count();
        let time = best(20, || {
            black_box(kinds(black_box(line)));
        });
        row(
            &format!("One alternation, `regex::bytes` capture groups, ASCII, {what}"),
            line.len(),
            (time, count),
        );
    }
    let unicode = regex::Regex::new(GENERIC_PATTERN).expect("compiles");
    let text = std::str::from_utf8(&non_ascii[..non_ascii.len() - 2]).unwrap_or_else(|e| {
        std::str::from_utf8(&non_ascii[..e.valid_up_to()]).expect("valid prefix")
    });
    let count = unicode.find_iter(text).count();
    let time = best(20, || {
        black_box(
            unicode
                .captures_iter(black_box(text))
                .map(|c| (1..=9).find(|g| c.get(*g).is_some()).unwrap_or(0))
                .sum::<usize>(),
        );
    });
    row(
        "One alternation, `regex::Regex` capture groups, Unicode, non-ASCII",
        text.len(),
        (time, count),
    );
    let time = best(50, || {
        black_box(serde_json::from_str::<serde_json::Value>(black_box(json)).expect("parses"));
    });
    row(
        "`serde_json::Value`, typical JSON line",
        json.len(),
        (time, 0),
    );

    // A frame of 60 token-dense 64 KiB rows, each drawn over an 8 KiB slice.
    println!();
    let rows: Vec<Vec<u8>> = (0..60).map(|_| dense.clone()).collect();
    let slice = 16_384u64..16_384 + CAP as u64;
    let window = slice_window(KIB_64 as u64, slice.clone());
    let mut cache = StyleCache::new();
    let mut frames = Vec::new();
    let mut overall = Duration::ZERO;
    while cache.len() < rows.len() {
        let mut budget = Budget::frame();
        for (ix, row) in rows.iter().enumerate() {
            let key = RowKey {
                snapshot: 1,
                row: ix as u64,
                slice: slice.clone(),
            };
            let bytes = &row[window.start as usize..window.end as usize];
            cache.style(key, &mut budget, |out| {
                Styler::Generic.style_slice(bytes, out);
                Styler::Generic.long_row_facts(row)
            });
        }
        overall += budget.spent();
        frames.push(budget.spent());
    }
    let worst = frames.iter().max().copied().unwrap_or_default();
    println!(
        "60 token-dense 64 KiB rows over 8 KiB slices: {} frames, the most styling in one frame {}, {} in all.",
        frames.len(),
        show(worst),
        show(overall),
    );

    // Detection over a 1000-line sample.
    let mut text = String::new();
    while text.len() < 1 << 20 {
        text.push_str(json);
        text.push('\n');
    }
    let lines = sample_lines(text.as_bytes(), false);
    let time = best(20, || {
        black_box(detect(black_box(&lines), Entry::ByContent));
    });
    println!(
        "Detecting JSON lines over a {}-line sample: {}.",
        lines.len(),
        show(time)
    );
}
