use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::*;
use crate::cli::{self, CliError, PerfOptions};

fn repo() -> PathBuf {
    // Read at run time: a path compiled in can name a deleted snapshot.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    Path::new(&manifest).join("../..")
}

fn shipped() -> Budgets {
    read(&repo().join("perf-budgets.toml")).expect("perf-budgets.toml parses")
}

#[test]
fn the_shipped_budgets_parse_and_budget_everything_perf_measures() {
    let budgets = shipped();
    for key in PERF_KEYS {
        assert!(budgets.perf.contains_key(*key), "no budget for {key}");
    }
    for (key, budget) in &budgets.perf {
        assert!(PERF_KEYS.contains(&key.as_str()), "{key}");
        assert!(
            budget.row.starts_with("PERF.md § "),
            "{key}: {}",
            budget.row
        );
    }
    // The benches C1 names: keystrokes, the tree, Cmd-P and search.
    for bench in [
        "fe-gpui/keystroke",
        "fe-project/tree",
        "fe-project/finder",
        "fe-project/search",
    ] {
        assert!(
            budgets.bench.values().any(|budget| budget.bench == bench),
            "no budget from {bench}"
        );
    }
    let smooth = &budgets.perf[SMOOTH_MISSED_VSYNCS];
    assert_eq!(smooth.max, 0., "smooth scrolling misses no vsync");
}

/// Every `.rs` file of `<crate>/<bench>`: `benches/<bench>.rs`, or the
/// files of `benches/<bench>/`.
fn bench_sources(bench: &str) -> String {
    let (krate, name) = bench.split_once('/').expect("<crate>/<bench>");
    let benches = repo().join("crates").join(krate).join("benches");
    let file = benches.join(format!("{name}.rs"));
    if file.is_file() {
        return std::fs::read_to_string(file).expect("the bench reads");
    }
    let dir = benches.join(name);
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|_| panic!("no bench {bench}"));
    let mut text = String::new();
    for entry in entries {
        let path = entry.expect("a dir entry").path();
        if path.extension().is_some_and(|extension| extension == "rs") {
            text += &std::fs::read_to_string(path).expect("the bench reads");
        }
    }
    text
}

/// The string literals in `source`, escapes left as they are.
fn literals(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let mut end = None;
        let mut escaped = false;
        for (at, char) in after.char_indices() {
            match char {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    end = Some(at);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        found.push(&after[..end]);
        rest = &after[end + 1..];
    }
    found
}

/// Whether `name` is `literal`, or what `format!` makes of it: each `{…}`
/// matches anything.
fn names(literal: &str, name: &str) -> bool {
    let mut parts = Vec::new();
    let mut rest = literal;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        parts.push(&rest[..open]);
        rest = &rest[open + close + 1..];
    }
    parts.push(rest);
    if parts.len() == 1 {
        return literal == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    let Some(mut name) = name.strip_prefix(first) else {
        return false;
    };
    for part in &parts[1..parts.len() - 1] {
        match name.find(part) {
            Some(at) => name = &name[at + part.len()..],
            None => return false,
        }
    }
    name.ends_with(last)
}

#[test]
fn every_bench_case_a_budget_can_name_is_one_its_bench_reports() {
    for (bench, cases) in BENCH_CASES {
        let source = bench_sources(bench);
        for id in *cases {
            let (group, case) = id.split_once('/').expect("<group>/<case>");
            assert!(
                source.contains(&format!("benchmark_group(\"{group}\")")),
                "{bench} has no group {group:?}"
            );
            assert!(
                literals(&source).iter().any(|literal| names(literal, case)),
                "{bench} has no case {case:?}"
            );
        }
    }
    for bench in PERCENTILE_BENCHES {
        assert!(
            bench_sources(bench).contains("percentiles.json"),
            "{bench} writes no percentiles"
        );
    }
    for (id, budget) in &shipped().bench {
        assert!(budget.row.starts_with("PERF.md § "), "{id}: {}", budget.row);
        for (stat, max) in &budget.max {
            assert!(*max > 0., "{id}: {stat} = {max}");
        }
    }
}

#[test]
fn a_format_string_names_the_cases_it_makes() {
    assert!(names("query {} chars", "query 20 chars"));
    assert!(!names("query {} chars", "walk 20 files"));
    assert!(names("rare literal", "rare literal"));
    assert!(!names("rare literal", "rare literal, capped"));
    assert_eq!(literals(r#"f("a\"b", "c")"#), [r#"a\"b"#, "c"]);
}

const PERF_ENTRY: &str = r#"
[perf."startup.warm.file_shown_ms"]
max = 240
row = "PERF.md § Startup"
"#;

#[test]
fn an_unknown_key_is_an_error() {
    let error = parse(&PERF_ENTRY.replace("startup.warm.file_shown_ms", "startup.lukewarm_ms"))
        .unwrap_err();
    assert!(error.contains("startup.lukewarm_ms"), "{error}");

    let error = parse(&format!("{PERF_ENTRY}\n[startup]\nx = 1\n")).unwrap_err();
    assert!(error.contains("[startup]"), "{error}");

    let error = parse(&format!("{PERF_ENTRY}limit = 3\n")).unwrap_err();
    assert!(error.contains("limit"), "{error}");

    let budget = |id: &str, bench: &str, stat: &str| {
        parse(&format!(
            "[bench.\"{id}\"]\nbench = \"{bench}\"\n{stat} = 1\nrow = \"PERF.md § Tree\"\n"
        ))
    };
    let open = "tree/open 100k-file root";
    assert!(budget(open, "fe-project/tree", "fastest_ms").is_ok());
    let error = budget(open, "fe-project/tree", "p99_ms").unwrap_err();
    assert!(error.contains("p99_ms"), "{error}");
    assert!(budget(open, "fe-project/tree", "slowest_ms").is_err());
    // A case its bench doesn't report, misspelled or another bench's.
    let error = budget("tree/open 100k-file rot", "fe-project/tree", "fastest_ms").unwrap_err();
    assert!(error.contains("tree/open 100k-file rot"), "{error}");
    let error = budget("finder/query 1 chars", "fe-project/tree", "fastest_ms").unwrap_err();
    assert!(error.contains("finder/query 1 chars"), "{error}");
    // A bench there's no such case list for.
    let error = budget(open, "fe-project/trees", "fastest_ms").unwrap_err();
    assert!(error.contains("fe-project/trees"), "{error}");
    assert!(
        budget(open, "tree", "fastest_ms").is_err(),
        "bench needs a crate"
    );
}

#[test]
fn a_budget_needs_a_number_and_its_row() {
    assert!(parse(PERF_ENTRY).is_ok());
    assert!(parse(&PERF_ENTRY.replace("max = 240", "max = \"240\"")).is_err());
    assert!(parse(&PERF_ENTRY.replace("max = 240", "max = -1")).is_err());
    assert!(parse(&PERF_ENTRY.replace("max = 240\n", "")).is_err());
    let error = parse(&PERF_ENTRY.replace("row = \"PERF.md § Startup\"\n", "")).unwrap_err();
    assert!(error.contains("row"), "{error}");
}

/// Every `--perf` value at its shipped budget, and `over` over it.
fn measured_at_budget(budgets: &Budgets, over: &str) -> BTreeMap<String, f64> {
    (budgets.perf.iter())
        .map(|(key, budget)| {
            let value = if key == over {
                budget.max + 1.
            } else {
                budget.max
            };
            (key.clone(), value)
        })
        .collect()
}

#[test]
fn a_value_over_one_budget_fails_naming_only_that_one() {
    let budgets = shipped();
    let check = check(&budgets, &measured_at_budget(&budgets, JUMP_MISSED_VSYNCS));
    assert_eq!(check.over, [JUMP_MISSED_VSYNCS]);
    assert!(
        check.summary().contains(JUMP_MISSED_VSYNCS),
        "{}",
        check.summary()
    );
    let over: Vec<_> = check
        .lines
        .iter()
        .filter(|line| line.contains("OVER"))
        .collect();
    assert_eq!(over.len(), 1, "{over:?}");
    assert!(over[0].contains(JUMP_MISSED_VSYNCS), "{}", over[0]);
    // Each measured value is printed beside its budget.
    assert_eq!(check.lines.len(), budgets.perf.len());

    let check = check_all_within(&budgets);
    assert!(!check.failed(), "{:?}", check.lines);
    assert!(!check.summary().contains("over"), "{}", check.summary());
}

fn check_all_within(budgets: &Budgets) -> Check {
    check(budgets, &measured_at_budget(budgets, ""))
}

#[test]
fn a_value_just_over_its_budget_is_over() {
    let budgets = shipped();
    let mut measured = measured_at_budget(&budgets, "");
    // Shown to 3 places, or in full where that would look within.
    for (value, shown) in [
        (12.504, "12.504 > 12.5"),
        (12.500_000_1, "12.5000001 > 12.5"),
    ] {
        measured.insert(ANIMATION_FRAME_MAX.to_owned(), value);
        let result = check(&budgets, &measured);
        assert_eq!(result.over, [ANIMATION_FRAME_MAX]);
        let line = result
            .lines
            .iter()
            .find(|line| line.contains("OVER"))
            .unwrap();
        assert!(line.contains(shown), "{line}");
    }
}

#[test]
fn only_the_other_launchs_startup_may_go_unmeasured() {
    // A warm launch measures no cold startup: listed, and passes.
    let budgets = shipped();
    let mut measured = measured_at_budget(&budgets, "");
    measured.remove(STARTUP_COLD);
    measured.insert("extra".to_owned(), 1.);
    let result = check(&budgets, &measured);
    assert!(!result.failed(), "{:?}", result.lines);
    let line = |check: &Check, key: &str| {
        (check.lines.iter())
            .find(|line| line.contains(key))
            .cloned()
            .unwrap_or_default()
    };
    assert!(line(&result, STARTUP_COLD).contains("not measured"));
    assert!(line(&result, "extra").contains("no budget"));

    // Any other value missing fails, named: a memory query that failed, a
    // scroll with too few frames for its p99, or neither startup.
    for gone in [
        &[MEMORY_FILE_SHOWN][..],
        &[MEMORY_SETTLED],
        &[SMOOTH_INTERVAL_P99],
        &[STARTUP_COLD, STARTUP_WARM],
    ] {
        let mut measured = measured_at_budget(&budgets, "");
        for key in gone {
            measured.remove(*key);
        }
        let result = check(&budgets, &measured);
        assert!(result.failed(), "{gone:?}");
        assert!(result.over.is_empty());
        let mut expected: Vec<_> = gone.to_vec();
        expected.sort();
        assert_eq!(result.missing, expected);
        for key in gone {
            assert!(line(&result, key).contains("MISSING"), "{key}");
            assert!(result.summary().contains(key), "{}", result.summary());
        }
    }
}

fn parse_cli(args: &[&str], cwd: &Path) -> Result<(cli::Cli, PerfOptions), CliError> {
    cli::parse_with_perf_in(args.iter().map(OsString::from).collect(), cwd)
}

#[test]
fn perf_takes_budgets_and_json_paths() {
    let cwd = Path::new(if cfg!(windows) { "C:/work" } else { "/work" });
    let (cli, options) = parse_cli(
        &[
            "--perf",
            "a.txt",
            "--budgets",
            "perf-budgets.toml",
            "--json=out/m.json",
        ],
        cwd,
    )
    .unwrap();
    assert!(cli.perf);
    assert_eq!(cli.targets.len(), 1);
    assert_eq!(cli.targets[0].path, cwd.join("a.txt"));
    assert_eq!(
        options,
        PerfOptions {
            budgets: Some(cwd.join("perf-budgets.toml")),
            json: Some(cwd.join("out/m.json")),
        }
    );
}

#[test]
fn without_either_flag_perf_parses_as_before() {
    let cwd = Path::new(if cfg!(windows) { "C:/work" } else { "/work" });
    let (cli, options) = parse_cli(&["--perf", "a.txt"], cwd).unwrap();
    assert!(cli.perf);
    assert_eq!(options, PerfOptions::default());
    // After `--`, they're paths.
    let (cli, options) = parse_cli(&["--perf", "--", "--json", "x"], cwd).unwrap();
    assert_eq!(options, PerfOptions::default());
    assert_eq!(cli.targets.len(), 2);
    assert_eq!(cli.targets[0].path, cwd.join("--json"));
}

#[test]
fn perf_options_need_perf_and_a_path() {
    let cwd = Path::new(if cfg!(windows) { "C:/work" } else { "/work" });
    let error = parse_cli(&["a.txt", "--json", "m.json"], cwd).unwrap_err();
    assert_eq!(error, CliError::PerfOnly("--json".into()));
    assert_eq!(error.exit_code(), 2);
    let error = parse_cli(&["--perf", "a.txt", "--budgets"], cwd).unwrap_err();
    assert_eq!(error, CliError::MissingValue("--budgets".into()));
    let error = parse_cli(&["--perf", "a.txt", "--json="], cwd).unwrap_err();
    assert_eq!(error, CliError::MissingValue("--json".into()));
    let error = parse_cli(&["--perf", "--budgets", "--", "a.txt"], cwd).unwrap_err();
    assert_eq!(error, CliError::MissingValue("--budgets".into()));
    // Not one of them: an unknown flag, as before.
    let error = parse_cli(&["--perf", "--jsonx", "a.txt"], cwd).unwrap_err();
    assert_eq!(error, CliError::UnknownFlag("--jsonx".into()));
}

/// `scripts/test-bench-budgets.sh`, bench-budgets.sh's fixture test, so the
/// gate runs it whenever fastedit is tested.
#[cfg(unix)]
#[test]
fn test_bench_budgets_passes() {
    run_fixture_test("scripts/test-bench-budgets.sh");
}

/// bench-compare.sh shares bench-budgets.sh's fastest sample
/// (criterion-fastest.jq) and fixtures (criterion-fixture.sh): its own
/// fixture test, run here too so a change to either is caught.
#[cfg(unix)]
#[test]
fn test_bench_compare_passes() {
    run_fixture_test("scripts/test-bench-compare.sh");
}

#[cfg(unix)]
fn run_fixture_test(path: &str) {
    let script = repo().join(path);
    let output = std::process::Command::new("sh")
        .arg(&script)
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.trim_end().ends_with("ok"),
        "{} failed:\n{stdout}{}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}
