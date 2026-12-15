//! Syntax diff cost: a generated 10,000-row Rust file against itself with
//! 50 scattered one-token edits, 20 blocks re-indented, and 20 blocks
//! wrapped in `if` (which needs the graph search); two unrelated 256 KiB
//! JavaScript files, the time to reach `Fallback::GraphLimit` with the
//! default `Limits`; and `parse_str` alone on 256 KiB of Rust, for scale.
//! See PERF.md § Syntax diff for numbers.
//!
//! Run with `cargo bench -p fe-structural --bench diff`.

use std::{fmt::Write as _, hint::black_box};

use criterion::{Criterion, criterion_group, criterion_main};
use fe_structural::{Fallback, Limits, syntax_diff};

/// Rows of Rust per block: a struct, a function with a match, a blank line.
const ROWS_PER_BLOCK: usize = 10;
const BLOCKS: usize = 1_000;

/// The function body's rows, unindented.
fn body(ix: usize, edit: bool) -> [String; 6] {
    let n = if edit { ix + 100_000 } else { ix };
    [
        format!("let y = x + {n};"),
        "match y % 3 {".to_string(),
        format!("    0 => y * {ix},"),
        format!("    1 => y + {},", ix % 7),
        "    _ => y,".to_string(),
        "}".to_string(),
    ]
}

/// One block of ten rows (the last blank). `indent` is prepended to the
/// body rows; `wrap` puts the body in an `if`.
fn rust_block(out: &mut String, ix: usize, edit: bool, indent: &str, wrap: bool) {
    writeln!(out, "struct Item{ix} {{ a: u32, b: u64 }}").unwrap();
    writeln!(out, "fn item_{ix}(x: u32) -> u32 {{").unwrap();
    if wrap {
        writeln!(out, "    if x > 0 {{").unwrap();
    }
    for line in body(ix, edit) {
        let extra = if wrap { "    " } else { "" };
        writeln!(out, "{indent}    {extra}{line}").unwrap();
    }
    if wrap {
        writeln!(out, "    }}").unwrap();
        // Keeps ten rows a block: the wrap's two rows replace the blank
        // one and the closing brace's own line is below.
    }
    writeln!(out, "}}").unwrap();
    if !wrap {
        writeln!(out).unwrap();
    }
}

/// The file of `BLOCKS` blocks; the flags pick the ones that differ.
fn rust_file(edited: bool, reindented: bool, wrapped: bool) -> String {
    let mut out = String::new();
    for ix in 0..BLOCKS {
        let edit = edited && ix % 20 == 3;
        let indent = if reindented && ix % 50 == 7 {
            "    "
        } else {
            ""
        };
        let wrap = wrapped && ix % 50 == 11;
        rust_block(&mut out, ix, edit, indent, wrap);
        if wrap {
            writeln!(out).unwrap();
        }
    }
    out
}

/// Two unrelated JS files near the byte cap: different names, shapes and
/// literals, so almost nothing matches and the search runs until it stops.
fn js_file(seed: usize) -> String {
    let mut out = String::new();
    let mut ix = 0;
    while out.len() < 256 * 1024 - 400 {
        match (ix + seed) % 3 {
            0 => writeln!(
                out,
                "function f{seed}_{ix}(a, b) {{ if (a > {ix}) {{ return [a, b, {seed}]; }} return a * b - {ix}; }}"
            ),
            1 => writeln!(
                out,
                "const o{seed}_{ix} = {{ k{ix}: \"s{seed}{ix}\", v: [{ix}, {}], w: () => {ix} + {seed} }};",
                ix * 3
            ),
            _ => writeln!(
                out,
                "for (let i = {ix}; i < {}; i++) {{ total{seed} += i * {seed}; }}",
                ix + 5
            ),
        }
        .unwrap();
        ix += 1;
    }
    out
}

fn benches(c: &mut Criterion) {
    let rust = fe_syntax::language_by_name("rust").expect("a default feature of fe-syntax");
    let js = fe_syntax::language_by_name("javascript").expect("a default feature of fe-syntax");
    let base = rust_file(false, false, false);
    assert_eq!(base.lines().count(), ROWS_PER_BLOCK * BLOCKS);
    let edits = rust_file(true, false, false);
    let reindent = rust_file(false, true, false);
    let wrap = rust_file(false, false, true);
    let (js_left, js_right) = (js_file(1), js_file(2));
    let limits = Limits::default();
    assert!(js_left.len() <= limits.max_bytes && js_right.len() <= limits.max_bytes);
    let mut big_rust = String::new();
    while big_rust.len() < 256 * 1024 - 200 {
        let ix = big_rust.len();
        rust_block(&mut big_rust, ix, false, "", false);
    }

    // Each case must do what its name says.
    for (name, right) in [("edits", &edits), ("reindent", &reindent), ("wrap", &wrap)] {
        let diff = syntax_diff(rust, &base, right, &limits, || false)
            .unwrap_or_else(|fallback| panic!("{name}: fell back: {fallback:?}"));
        assert_eq!(diff.novel[1].is_empty(), name == "reindent", "{name}");
    }
    assert_eq!(
        syntax_diff(js, &js_left, &js_right, &limits, || false).map(|_| ()),
        Err(Fallback::GraphLimit),
        "the worst case reaches the limit"
    );

    let mut group = c.benchmark_group("syntax diff");
    group.sample_size(20);
    group.bench_function("10k-rust 50 edits", |b| {
        b.iter(|| black_box(syntax_diff(rust, &base, &edits, &limits, || false)))
    });
    group.bench_function("10k-rust reindent", |b| {
        b.iter(|| black_box(syntax_diff(rust, &base, &reindent, &limits, || false)))
    });
    group.bench_function("10k-rust wrap", |b| {
        b.iter(|| black_box(syntax_diff(rust, &base, &wrap, &limits, || false)))
    });
    group.bench_function("256k-js worst", |b| {
        b.iter(|| black_box(syntax_diff(js, &js_left, &js_right, &limits, || false)))
    });
    group.bench_function("parse 256k-rust", |b| {
        b.iter(|| black_box(fe_syntax::parse_str(rust, &big_rust, || false)))
    });
    group.finish();
}

criterion_group!(diff_benches, benches);
criterion_main!(diff_benches);
