//! Hostile text through each built-in grammar that stays native: its C
//! external scanner runs with the app's rights, so an input that hangs or
//! aborts it hangs or kills the editor. The fuzz target
//! `fuzz/fuzz_targets/native_scanners.rs` looks for memory errors under
//! AddressSanitizer by hand; this runs in the gate, on stable and without a
//! sanitizer, so it catches aborts, panics and hangs.
//!
//! For each grammar a fixed-seed generator mutates the target's seeds,
//! `fuzz/seeds/native_scanners/<language>/` (the golden sample and a few
//! hand-written shapes for its scanner): byte flips, splices, truncations,
//! runs of the scanner's delimiters, NUL and lone surrogates, each parsed
//! fresh and then edited with incremental reparses. Fixed shapes add
//! 10,000-deep nesting and a 1 MiB single line. Every parse must end, with a
//! tree or as fe-syntax's bounded parse giving up, within its caps, and
//! nothing may panic. It also replays `fuzz/regressions/native_scanners/` as
//! a crash-only check, as the target runs an input: parses and edits, then a
//! walk of the tree and a highlight. Each grammar's cases and each replay run
//! on a thread of their own, never joined, so a scanner stuck in C fails the
//! test at [`LIMIT`] instead of holding it up.
//!
//! `native_scanner_inputs_long`, ignored, runs `NATIVE_SCANNER_CASES`
//! (default 100,000) mutated cases spread over the grammars:
//! `NATIVE_SCANNER_CASES=1000000 cargo test --release -p fe-syntax --test
//! native_scanner_inputs -- --ignored`.

#![cfg(all(
    feature = "css",
    feature = "javascript",
    feature = "just",
    feature = "lua",
    feature = "rust",
    feature = "toml",
    feature = "typescript",
))]

use std::{
    fs,
    ops::Range,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use fe_buffer::{Bias, Buffer, Origin, Text};
use fe_syntax::{HighlightSpan, Syntax, language_by_name, language_names, loaded_language};
use rand::{Rng, SeedableRng, rngs::StdRng};

/// A grammar, and the text its scanner reacts to.
struct Grammar {
    name: &'static str,
    /// Tokens the scanner (or the lexer just before it) decides on.
    delimiters: &'static [&'static str],
    /// Text before the nesting, an opener and its closer: repeated
    /// [`DEPTH`] times each they nest that deep.
    nest: (&'static str, &'static str, &'static str),
    /// A line of [`LONG_LINE`] bytes the scanner reads as one token: its
    /// start, and the text repeated to fill it.
    long: (&'static str, &'static str),
}

/// The built-in grammars with a C external scanner that stay native, from
/// `docs/decisions/mmtvcy52fr-native-grammars-as-wasm.md` (T2173). The fuzz
/// target's `NATIVE` holds the same names.
const NATIVE: [Grammar; 8] = [
    Grammar {
        name: "css",
        delimiters: &[
            " ", "\t", ":", "::", "{", "}", "/*", "*/", "\"", "url(", "&", ">",
        ],
        nest: ("", "a{", "}"),
        long: ("a", " "),
    },
    Grammar {
        name: "javascript",
        delimiters: &[
            "`", "${", "}", "/", "/*", "<!--", "-->", "?", "?.", "||", "\\u{", "<a>", "</a>", "\n",
        ],
        nest: ("x = ", "`${", "}`"),
        long: ("x = `", "a"),
    },
    Grammar {
        name: "just",
        delimiters: &[
            "{{", "}}", "{", "\\\n", "\n\t", "\n    ", "#!", "@", "-", "\n", ":",
        ],
        // Parentheses in one interpolation. Repeating `{{(` instead is
        // superlinear in tree-sitter-just, past the parse cap at this depth:
        // finding 6 in docs/decisions/khgdxezget-fuzzing.md.
        nest: ("a:\n\techo {{", "(", ")"),
        long: ("a:\n\techo ", "a"),
    },
    Grammar {
        name: "lua",
        delimiters: &[
            "[[", "]]", "[==[", "]==]", "--[[", "--[==[", "=", "[", "]", "\n",
        ],
        nest: ("a = ", "{", "}"),
        long: ("a = [==[", "a"),
    },
    Grammar {
        name: "rust",
        delimiters: &[
            "r#\"", "\"#", "#", "/*", "*/", "/**", "/*!", "///", "//!", "\"", "1.", "b'", "\\",
        ],
        nest: ("", "/*", "*/"),
        long: ("/* ", "a"),
    },
    Grammar {
        name: "toml",
        delimiters: &["\"\"\"", "'''", "\"", "'", "\\", "[", "]]", "=", " ", "\n"],
        nest: ("a = ", "[", "]"),
        long: ("a = \"\"\"", "a"),
    },
    Grammar {
        name: "typescript",
        delimiters: &[
            "`",
            "${",
            "}",
            "/",
            "<T>",
            "(): void\n",
            "?",
            "||",
            "\\u{",
            "\n",
        ],
        nest: ("let x = ", "`${", "}`"),
        long: ("let x = `", "a"),
    },
    Grammar {
        name: "tsx",
        delimiters: &["`", "${", "}", "<a>", "</a>", "{", "<T,>", "/", "\n"],
        nest: ("x = ", "<a>{", "}</a>"),
        long: ("x = <a>", "a"),
    },
];

/// Mutated cases per grammar in the gate.
const CASES: usize = 300;
const DEPTH: usize = 10_000;
const LONG_LINE: usize = 1024 * 1024;
/// The most edits a case makes after its first parse.
const MAX_EDITS: usize = 8;
/// fe-syntax's parse caps, 2 s for an incremental attempt and then 5 s from
/// scratch (`ParseJob::run`), plus 3 s for a loaded machine. A parse that
/// takes longer has hung.
const PARSE_CAP: Duration = Duration::from_secs(10);
/// How long a grammar's cases, or a replay, may take before it counts as
/// hung. A replay makes up to nine parses, each within [`PARSE_CAP`].
const LIMIT: Duration = Duration::from_secs(60);

/// Panics seen anywhere, including the ones fe-syntax catches and turns into
/// plain text: those count as failures here.
static PANICS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn hostile_inputs_end_in_every_native_scanner() {
    let started = Instant::now();
    assert_eq!(seeded(), names(), "a seed directory per native grammar");
    count_panics();
    // The replays alongside the cases: one whose parse still runs to the cap
    // takes 5 s.
    let mut jobs = grammar_jobs(CASES, true);
    jobs.extend(regressions().into_iter().map(|(file, name, input)| {
        let job: Job = Box::new(move || replay(name, &input));
        (file, job)
    }));
    finish(jobs, LIMIT);
    assert_eq!(PANICS.load(Ordering::Relaxed), 0, "nothing panics");
    for name in language_names() {
        assert!(
            names().contains(&name) || loaded_language(name).is_none(),
            "{name} isn't native, so it is never loaded"
        );
    }
    eprintln!("took {:?}", started.elapsed());
}

/// The hang guard itself: a job stuck for good is reported by name at the
/// limit, without waiting for it.
#[test]
fn a_stuck_job_fails_at_the_limit() {
    let started = Instant::now();
    let jobs: Vec<(String, Job)> = vec![
        (
            "stuck".to_owned(),
            Box::new(|| {
                loop {
                    std::thread::park();
                }
            }),
        ),
        ("quick".to_owned(), Box::new(|| {})),
    ];
    assert_eq!(
        within(jobs, Duration::from_millis(200)),
        Err(vec!["stuck".to_owned()])
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
#[ignore = "long: run by hand"]
fn native_scanner_inputs_long() {
    let cases: usize = std::env::var("NATIVE_SCANNER_CASES")
        .map(|cases| cases.parse().expect("NATIVE_SCANNER_CASES is a number"))
        .unwrap_or(100_000);
    count_panics();
    let cases = cases.div_ceil(NATIVE.len());
    finish(
        grammar_jobs(cases, false),
        LIMIT.mul_f64((cases as f64 / CASES as f64).max(1.0)),
    );
    assert_eq!(PANICS.load(Ordering::Relaxed), 0, "nothing panics");
}

type Job = Box<dyn FnOnce() + Send>;

/// For each grammar, `cases` mutated cases plus the fixed shapes if
/// `shapes`, named for the grammar.
fn grammar_jobs(cases: usize, shapes: bool) -> Vec<(String, Job)> {
    NATIVE
        .iter()
        .enumerate()
        .map(|(index, grammar)| {
            let job: Job = Box::new(move || run_grammar(grammar, index as u64, cases, shapes));
            (grammar.name.to_owned(), job)
        })
        .collect()
}

/// Runs `jobs` (see [`within`]), failing the test if any is still running
/// after `limit`.
fn finish(jobs: Vec<(String, Job)>, limit: Duration) {
    if let Err(hung) = within(jobs, limit) {
        panic!("{hung:?} didn't finish within {limit:?}");
    }
}

/// Runs each job on a thread of its own and waits up to `limit` for them all:
/// the names of those still running then. A stuck job is left running, never
/// joined, so it can't hold up the test past `limit`; a job that panics ends
/// there, and [`count_panics`] counts it.
fn within(jobs: Vec<(String, Job)>, limit: Duration) -> Result<(), Vec<String>> {
    let deadline = Instant::now() + limit;
    let mut running: Vec<String> = jobs.iter().map(|(name, _)| name.clone()).collect();
    let (sender, receiver) = mpsc::channel();
    for (name, job) in jobs {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(AssertUnwindSafe(job));
            let _ = sender.send(name);
        });
    }
    drop(sender);
    while !running.is_empty() {
        match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(name) => running.retain(|running| *running != name),
            Err(_) => return Err(running),
        }
    }
    Ok(())
}

fn run_grammar(grammar: &Grammar, seed: u64, cases: usize, shapes: bool) {
    let seeds = seeds(grammar.name);
    let mut rng = StdRng::seed_from_u64(0x5ca7_0000 + seed);
    if shapes {
        for text in shaped(grammar) {
            let edits = edits(&mut rng, grammar, &text);
            parse(grammar.name, &text, &edits);
        }
    }
    for _ in 0..cases {
        let text = mutate(&mut rng, grammar, &seeds);
        let edits = edits(&mut rng, grammar, &text);
        parse(grammar.name, &text, &edits);
    }
}

/// A saved input, run as the fuzz target runs it: [`parse`], then a walk of
/// every node of the tree and a highlight of the whole text.
fn replay(name: &str, input: &Input) {
    let (syntax, len) = parse(name, &input.text, &input.edits);
    if let Some(tree) = syntax.tree() {
        let mut cursor = tree.walk();
        'walk: loop {
            let node = cursor.node();
            std::hint::black_box((
                node.kind(),
                node.byte_range(),
                node.start_position(),
                node.is_error(),
                node.is_missing(),
                cursor.field_name(),
            ));
            if cursor.goto_first_child() || cursor.goto_next_sibling() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
    }
    highlights(&syntax, 0..len);
}

/// Highlights `range`, compiling the injected languages it needs that are
/// native: the fuzz target's `highlights`.
fn highlights(syntax: &Syntax, range: Range<usize>) -> Vec<HighlightSpan> {
    loop {
        let spans = syntax.highlights(range.clone());
        let missing: Vec<_> = syntax
            .take_missing_languages()
            .into_iter()
            .filter(|name| names().contains(name))
            .collect();
        if missing.is_empty() {
            return spans;
        }
        for name in missing {
            language_by_name(name);
        }
    }
}

/// Parses `text` from scratch, then makes each edit with an incremental
/// reparse, and returns the syntax and the text's final length. Each parse
/// must end within [`PARSE_CAP`], with a tree or giving up; a panic is
/// counted by [`count_panics`].
fn parse(name: &str, text: &str, edits: &[(u16, u16, String)]) -> (Syntax, usize) {
    let language = language_by_name(name).expect("every native grammar is built in");
    let mut buffer = Buffer::new(text);
    assert!(
        buffer.len() <= language.parse_limit(),
        "{name}: parsed whole"
    );
    let mut syntax = Syntax::new(language, buffer.current());
    reparse(name, &mut syntax);
    for (start, end, insert) in edits {
        let start = boundary(buffer.text(), *start);
        let end = boundary(buffer.text(), *end);
        buffer.edit(
            [(start.min(end)..start.max(end), insert.as_str())],
            Origin::User,
        );
        syntax.edit(buffer.current());
        reparse(name, &mut syntax);
    }
    (syntax, buffer.len())
}

fn reparse(name: &str, syntax: &mut Syntax) {
    if !syntax.needs_parse() {
        // Given up on after an earlier parse: plain text from here on.
        return;
    }
    let started = Instant::now();
    syntax.finish(syntax.parse_job().run());
    let took = started.elapsed();
    assert!(took <= PARSE_CAP, "{name}: a parse took {took:?}");
    assert!(
        syntax.tree().is_some() || syntax.failed(),
        "{name}: a parse ends with a tree or gives up"
    );
}

/// Counts every panic in [`PANICS`], then reports it as usual.
fn count_panics() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            PANICS.fetch_add(1, Ordering::Relaxed);
            report(info);
        }));
    });
}

/// The fixed shapes: nesting [`DEPTH`] deep, closed and left open, and one
/// line of [`LONG_LINE`] bytes that the scanner reads as one token.
fn shaped(grammar: &Grammar) -> Vec<String> {
    let (before, open, close) = grammar.nest;
    let opened = format!("{before}{}x", open.repeat(DEPTH));
    let closed = format!("{opened}{}\n", close.repeat(DEPTH));
    let (start, fill) = grammar.long;
    let line = format!(
        "{start}{}",
        fill.repeat((LONG_LINE - start.len()) / fill.len())
    );
    vec![opened, closed, line]
}

/// One variant of a seed, by one or more of the mutations.
fn mutate(rng: &mut StdRng, grammar: &Grammar, seeds: &[Vec<u8>]) -> String {
    let mut bytes = seeds[rng.random_range(0..seeds.len())].clone();
    for _ in 0..rng.random_range(1..=3) {
        let at = rng.random_range(0..=bytes.len());
        match rng.random_range(0..6) {
            // Byte flips: lossily decoded, a broken sequence becomes U+FFFD.
            0 => {
                for _ in 0..rng.random_range(1..=8) {
                    if !bytes.is_empty() {
                        let at = rng.random_range(0..bytes.len());
                        bytes[at] ^= 1 << rng.random_range(0..8);
                    }
                }
            }
            // A splice from another seed.
            1 => {
                let other = &seeds[rng.random_range(0..seeds.len())];
                let start = rng.random_range(0..=other.len());
                let end = rng.random_range(start..=other.len());
                bytes.splice(at..at, other[start..end].iter().copied());
            }
            // Truncation, from the end or the start.
            2 => {
                if rng.random_bool(0.5) {
                    bytes.truncate(at);
                } else {
                    bytes.drain(..at);
                }
            }
            // A delimiter, many times over.
            3 => {
                let delimiter = grammar.delimiters[rng.random_range(0..grammar.delimiters.len())];
                let run = delimiter.repeat(rng.random_range(1..=300));
                bytes.splice(at..at, run.into_bytes());
            }
            // NUL, a lone surrogate's bytes (U+FFFD each once decoded) and
            // the escapes that name one.
            4 => {
                let hostile: [&[u8]; 5] = [
                    b"\0",
                    b"\xed\xa0\x80",
                    b"\xed\xbf\xbf",
                    b"\\uD800",
                    b"\\u{D800}",
                ];
                bytes.splice(
                    at..at,
                    hostile[rng.random_range(0..hostile.len())].iter().copied(),
                );
            }
            // Random bytes.
            _ => {
                let len = rng.random_range(1..=16);
                bytes.splice(at..at, (0..len).map(|_| rng.random::<u8>()));
            }
        }
    }
    decode(&bytes)
}

/// Up to [`MAX_EDITS`] edits, as the fuzz target's edit script holds them:
/// raw offsets, made char boundaries when applied.
fn edits(rng: &mut StdRng, grammar: &Grammar, text: &str) -> Vec<(u16, u16, String)> {
    let span = u16::try_from(text.len() + 1).unwrap_or(u16::MAX);
    (0..rng.random_range(0..=MAX_EDITS))
        .map(|_| {
            let start = rng.random_range(0..span);
            let end = start.saturating_add(rng.random_range(0..32));
            let insert = match rng.random_range(0..3) {
                0 => String::new(),
                1 => grammar.delimiters[rng.random_range(0..grammar.delimiters.len())]
                    .repeat(rng.random_range(1..=4)),
                _ => decode(
                    &(0..rng.random_range(1..=8))
                        .map(|_| rng.random::<u8>())
                        .collect::<Vec<_>>(),
                ),
            };
            (start, end, insert)
        })
        .collect()
}

/// A fuzz input decoded as the target decodes it: the text up to the first
/// `0xff`, then edit records of a `u16` start and end, a length byte and the
/// inserted bytes. See `fuzz/fuzz_targets/native_scanners.rs`.
struct Input {
    text: String,
    edits: Vec<(u16, u16, String)>,
}

impl Input {
    fn decode(data: &[u8]) -> Self {
        let (text, mut script) = match data.iter().position(|&byte| byte == 0xff) {
            Some(at) => (&data[..at], &data[at + 1..]),
            None => (data, &[][..]),
        };
        let mut edits = Vec::new();
        while let [s0, s1, e0, e1, len, rest @ ..] = script
            && edits.len() < MAX_EDITS
            && rest.len() >= usize::from(*len)
        {
            let (insert, rest) = rest.split_at(usize::from(*len));
            edits.push((
                u16::from_le_bytes([*s0, *s1]),
                u16::from_le_bytes([*e0, *e1]),
                decode(insert),
            ));
            script = rest;
        }
        Self {
            text: decode(text),
            edits,
        }
    }
}

/// Each saved crash, `fuzz/regressions/native_scanners/<language>-<hash>`:
/// its file name, the grammar that gives and the input.
fn regressions() -> Vec<(String, &'static str, Input)> {
    let dir = repository().join("fuzz/regressions/native_scanners");
    let mut found = Vec::new();
    for entry in fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let path = entry.expect("the directory is readable").path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        if file == "README.md" {
            continue;
        }
        let name = names()
            .into_iter()
            .find(|name| {
                file.strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('-'))
            })
            .unwrap_or_else(|| panic!("{file}: named <language>-<hash> for a native grammar"));
        let data = fs::read(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
        found.push((file, name, Input::decode(&data)));
    }
    found
}

/// The seeds for `name`, the fuzz target's corpus to start from.
fn seeds(name: &str) -> Vec<Vec<u8>> {
    let dir = repository().join("fuzz/seeds/native_scanners").join(name);
    let mut seeds: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| {
            fs::read(entry.expect("the seeds are readable").path()).expect("a seed is readable")
        })
        .collect();
    seeds.sort();
    assert!(!seeds.is_empty(), "{name} has seeds");
    seeds
}

/// The languages `fuzz/seeds/native_scanners/` has a directory for.
fn seeded() -> Vec<&'static str> {
    let dir = repository().join("fuzz/seeds/native_scanners");
    let mut found: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| {
            entry
                .expect("the directory is readable")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .map(|dir| {
            *names()
                .iter()
                .find(|name| **name == dir)
                .unwrap_or_else(|| panic!("{dir} isn't native"))
        })
        .collect();
    found.sort_unstable();
    found
}

fn names() -> Vec<&'static str> {
    let mut names: Vec<_> = NATIVE.iter().map(|grammar| grammar.name).collect();
    names.sort_unstable();
    names
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `bytes` as UTF-8 with `\n` line endings, as a buffer holds it: the fuzz
/// target's `decode`, without its length cap.
fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// An offset into `text` from a raw one, moved back to a char boundary: the
/// fuzz target's `boundary`.
fn boundary(text: &Text, raw: u16) -> usize {
    text.clip_offset(usize::from(raw) % (text.len() + 1), Bias::Left)
}
