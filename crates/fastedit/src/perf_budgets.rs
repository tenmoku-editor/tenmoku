//! `perf-budgets.toml`, at the top of the repository beside PERF.md: the
//! most each measured number may be. `tenmoku --perf <file> --budgets <toml>`
//! checks its `[perf]` section, `scripts/bench-budgets.sh` its `[bench]`
//! section against criterion's results.
//!
//! ```toml
//! [perf."startup.warm.file_shown_ms"]   # a key `--perf --json` writes
//! max = 240
//! row = "PERF.md § …"                   # the number the budget came from
//!
//! [bench."finder/query 1 chars"]        # a criterion case's full id
//! bench = "fe-project/finder"           # `cargo bench -p fe-project --bench finder`
//! fastest_ms = 2.4                      # its fastest sample's time
//! row = "PERF.md § …"
//! ```
//!
//! A `[bench]` entry from a bench in [`PERCENTILE_BENCHES`] may instead give
//! `p50_ms` and `p99_ms`, which that bench writes to `percentiles.json`.

use std::{collections::BTreeMap, fmt::Write as _, path::Path};

/// Launch to the file shown, a launch that reached `main` quickly.
pub(crate) const STARTUP_WARM: &str = "startup.warm.file_shown_ms";
/// Launch to the file shown, a launch that was slow to reach `main`: the
/// first run of a newly written executable, which macOS checks first.
pub(crate) const STARTUP_COLD: &str = "startup.cold.file_shown_ms";
pub(crate) const SMOOTH_INTERVAL_P99: &str = "scroll.smooth.interval_p99_ms";
pub(crate) const SMOOTH_MISSED_VSYNCS: &str = "scroll.smooth.missed_vsyncs";
pub(crate) const JUMP_INTERVAL_P99: &str = "scroll.jump.interval_p99_ms";
pub(crate) const JUMP_MISSED_VSYNCS: &str = "scroll.jump.missed_vsyncs";
/// The process's memory when the file is shown: the physical footprint on
/// macOS, the resident set on Linux, the working set on Windows.
pub(crate) const MEMORY_FILE_SHOWN: &str = "memory.file_shown_mb";
/// The same, once a background parse has had time to land.
pub(crate) const MEMORY_SETTLED: &str = "memory.settled_mb";
/// The longest animation: from the first frame drawn with a kiln-ui tween
/// running to the first in which it's done.
pub(crate) const ANIMATION_LONGEST: &str = "animation.longest_ms";
/// The longest interval between two frames of one animation.
pub(crate) const ANIMATION_FRAME_MAX: &str = "animation.frame_max_ms";

/// Every key `tenmoku --perf` measures.
pub(crate) const PERF_KEYS: &[&str] = &[
    STARTUP_WARM,
    STARTUP_COLD,
    SMOOTH_INTERVAL_P99,
    SMOOTH_MISSED_VSYNCS,
    JUMP_INTERVAL_P99,
    JUMP_MISSED_VSYNCS,
    MEMORY_FILE_SHOWN,
    MEMORY_SETTLED,
    ANIMATION_LONGEST,
    ANIMATION_FRAME_MAX,
];

/// What a `[bench]` budget can bound: the fastest sample criterion kept.
const FASTEST: &str = "fastest_ms";
/// The percentiles over single iterations that a bench in
/// [`PERCENTILE_BENCHES`] writes beside criterion's `sample.json`.
const PERCENTILES: [&str; 2] = ["p50_ms", "p99_ms"];

/// Benches that write `percentiles.json` per case: the keystroke bench's
/// samples are batches of keystrokes, so criterion's own can't give a p99.
pub(crate) const PERCENTILE_BENCHES: &[&str] = &["fe-gpui/keystroke"];

/// The criterion cases a `[bench]` budget can name, by bench, as full ids:
/// a budget for anything else is an error, since bench-budgets.sh would only
/// ever find it missing. The tests check each against its bench's source;
/// budgeting a new case means listing it here.
pub(crate) const BENCH_CASES: &[(&str, &[&str])] = &[
    (
        "fe-gpui/keystroke",
        &[
            "keystroke/type/small",
            "keystroke/type/10k-rust",
            "keystroke/type/1m-plain",
            "keystroke/move/10k-rust",
            "keystroke/type/during-parse",
            "keystroke/move/long-row",
            "keystroke/type/diff-base",
            "keystroke/type/100-carets",
        ],
    ),
    (
        "fe-project/tree",
        &[
            "tree/open 100k-file root",
            "tree/expand 10k-file dir",
            "tree/apply 1k-path batch",
        ],
    ),
    (
        "fe-project/finder",
        &[
            "finder/walk 100k files",
            "finder/query 1 chars",
            "finder/query 3 chars",
            "finder/query 8 chars",
            "finder/query 20 chars",
        ],
    ),
    (
        "fe-project/search",
        &[
            "search 10k files/rare literal",
            "search 10k files/common literal, capped",
            "search 10k files/regex",
            "search 10k files/rare regex, text anchor",
            "search 10k files/whole word, case-insensitive",
            "search 10k files/first batch",
        ],
    ),
    (
        "fe-structural/diff",
        &[
            "syntax diff/10k-rust 50 edits",
            "syntax diff/10k-rust wrap",
            "syntax diff/256k-js worst",
        ],
    ),
    (
        "fe-nav/nav",
        &[
            "code search 10k files/build default threads",
            "code search 10k files/query 3 words",
            "code search 10k files/query rare identifier",
            "code search 10k files/query 8 words",
        ],
    ),
];

/// A parsed budgets file.
#[derive(Debug)]
pub(crate) struct Budgets {
    /// By `--perf` key.
    pub(crate) perf: BTreeMap<String, Budget>,
    /// By criterion full id.
    pub(crate) bench: BTreeMap<String, BenchBudget>,
}

#[derive(Debug)]
pub(crate) struct Budget {
    pub(crate) max: f64,
    /// The PERF.md row the budget came from.
    pub(crate) row: String,
}

/// Only the tests read these here: scripts/bench-budgets.sh checks them.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct BenchBudget {
    /// `<crate>/<bench>`, as `cargo bench -p <crate> --bench <bench>`.
    pub(crate) bench: String,
    /// `fastest_ms`, `p50_ms` or `p99_ms`, each with its budget.
    pub(crate) max: BTreeMap<String, f64>,
    pub(crate) row: String,
}

/// Reads and parses the budgets file at `path`.
pub(crate) fn read(path: &Path) -> Result<Budgets, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    parse(&text)
}

/// [`read`], or says why not on stderr and exits 2: `--budgets` reads the
/// file before the run, which takes a while, so a bad file stops it first.
pub(crate) fn read_or_exit(path: &Path) -> Budgets {
    read(path).unwrap_or_else(|error| {
        eprintln!("tenmoku: {}: {error}", path.display());
        std::process::exit(2)
    })
}

/// Parses a budgets file. Anything it doesn't know is an error: a key
/// nothing measures would never be checked.
pub(crate) fn parse(text: &str) -> Result<Budgets, String> {
    let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut budgets = Budgets {
        perf: BTreeMap::new(),
        bench: BTreeMap::new(),
    };
    for (section, entries) in table {
        let entries = entries
            .as_table()
            .ok_or_else(|| format!("[{section}] isn't a table"))?;
        match section.as_str() {
            "perf" => {
                for (key, entry) in entries {
                    budgets.perf.insert(key.clone(), perf_budget(key, entry)?);
                }
            }
            "bench" => {
                for (key, entry) in entries {
                    budgets.bench.insert(key.clone(), bench_budget(key, entry)?);
                }
            }
            _ => return Err(format!("unknown section [{section}]")),
        }
    }
    Ok(budgets)
}

fn perf_budget(key: &str, entry: &toml::Value) -> Result<Budget, String> {
    if !PERF_KEYS.contains(&key) {
        return Err(format!(
            "unknown key perf.\"{key}\": --perf measures no such value"
        ));
    }
    let what = format!("perf.\"{key}\"");
    let entry = fields(&what, entry, &["max", "row"])?;
    Ok(Budget {
        max: number(&what, entry, "max")?.ok_or_else(|| format!("{what} has no max"))?,
        row: row(&what, entry)?,
    })
}

fn bench_budget(key: &str, entry: &toml::Value) -> Result<BenchBudget, String> {
    let what = format!("bench.\"{key}\"");
    let entry = fields(
        &what,
        entry,
        &["bench", "row", FASTEST, PERCENTILES[0], PERCENTILES[1]],
    )?;
    let bench = (entry.get("bench").and_then(toml::Value::as_str))
        .ok_or_else(|| format!("{what} needs bench = \"<crate>/<bench>\""))?;
    let Some((_, cases)) = BENCH_CASES.iter().find(|(known, _)| *known == bench) else {
        return Err(format!(
            "{what}: unknown bench {bench} (perf_budgets.rs lists the benches a budget can name)"
        ));
    };
    if !cases.contains(&key) {
        return Err(format!(
            "unknown key {what}: {bench} reports no such case (perf_budgets.rs lists them)"
        ));
    }
    let mut max = BTreeMap::new();
    for stat in [FASTEST, PERCENTILES[0], PERCENTILES[1]] {
        if let Some(value) = number(&what, entry, stat)? {
            if PERCENTILES.contains(&stat) && !PERCENTILE_BENCHES.contains(&bench) {
                return Err(format!("{what}: {bench} reports no {stat}, only {FASTEST}"));
            }
            max.insert(stat.to_owned(), value);
        }
    }
    if max.is_empty() {
        return Err(format!(
            "{what} has no budget ({FASTEST}, or p50_ms and p99_ms)"
        ));
    }
    Ok(BenchBudget {
        bench: bench.to_owned(),
        max,
        row: row(&what, entry)?,
    })
}

/// `entry` as a table holding only `allowed` fields.
fn fields<'a>(
    what: &str,
    entry: &'a toml::Value,
    allowed: &[&str],
) -> Result<&'a toml::Table, String> {
    let entry = entry
        .as_table()
        .ok_or_else(|| format!("{what} isn't a table"))?;
    match entry
        .keys()
        .find(|field| !allowed.contains(&field.as_str()))
    {
        Some(field) => Err(format!("unknown field {what}.{field}")),
        None => Ok(entry),
    }
}

/// `entry.field` as a number at or over 0, if it's there.
fn number(what: &str, entry: &toml::Table, field: &str) -> Result<Option<f64>, String> {
    let Some(value) = entry.get(field) else {
        return Ok(None);
    };
    let number = match value {
        toml::Value::Integer(value) => *value as f64,
        toml::Value::Float(value) => *value,
        _ => return Err(format!("{what}.{field} isn't a number")),
    };
    if !number.is_finite() || number < 0. {
        return Err(format!("{what}.{field} isn't a number at or over 0"));
    }
    Ok(Some(number))
}

fn row(what: &str, entry: &toml::Table) -> Result<String, String> {
    (entry.get("row").and_then(toml::Value::as_str))
        .filter(|row| row.starts_with("PERF.md"))
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} needs row = \"PERF.md …\", the number it came from"))
}

/// `measured` against the `[perf]` budgets.
#[derive(Debug)]
pub(crate) struct Check {
    /// One line per budget, then one per measured value without a budget.
    pub(crate) lines: Vec<String>,
    /// The keys measured over their budgets, in key order.
    pub(crate) over: Vec<String>,
    /// The budgeted keys not measured, in key order: all but a startup
    /// whose other launch (warm or cold) was measured.
    pub(crate) missing: Vec<String>,
}

impl Check {
    /// The line that ends the report.
    pub(crate) fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.over.is_empty() {
            parts.push(format!("over: {}", self.over.join(", ")));
        }
        if !self.missing.is_empty() {
            parts.push(format!("not measured: {}", self.missing.join(", ")));
        }
        if parts.is_empty() {
            "budgets: every value is measured and within its budget".to_owned()
        } else {
            format!("budgets: {}", parts.join("; "))
        }
    }

    /// Whether a value is over its budget or one wasn't measured.
    pub(crate) fn failed(&self) -> bool {
        !self.over.is_empty() || !self.missing.is_empty()
    }
}

/// Each measured value beside its budget. A budget with no value fails as
/// not measured, but for a launch's other startup (the warm launch's on a
/// cold launch), which is listed and doesn't.
pub(crate) fn check(budgets: &Budgets, measured: &BTreeMap<String, f64>) -> Check {
    let mut lines = Vec::new();
    let mut over = Vec::new();
    let mut missing = Vec::new();
    let other_launch = |key: &str| match key {
        STARTUP_WARM => measured.contains_key(STARTUP_COLD),
        STARTUP_COLD => measured.contains_key(STARTUP_WARM),
        _ => false,
    };
    for (key, budget) in &budgets.perf {
        let mut line = String::new();
        match measured.get(key) {
            Some(&value) if value > budget.max => {
                over.push(key.clone());
                // Unrounded if rounding would hide that it's over.
                let mut text = value_text(value);
                if text.parse::<f64>().is_ok_and(|shown| shown <= budget.max) {
                    text = value.to_string();
                }
                write!(
                    line,
                    "budget: OVER {key} {text} > {} ({})",
                    value_text(budget.max),
                    budget.row
                )
            }
            Some(&value) => {
                write!(
                    line,
                    "budget: ok   {key} {} <= {}",
                    value_text(value),
                    value_text(budget.max)
                )
            }
            None if other_launch(key) => write!(
                line,
                "budget: -    {key} not measured (the other launch was), budget {}",
                value_text(budget.max)
            ),
            None => {
                missing.push(key.clone());
                write!(
                    line,
                    "budget: MISSING {key} not measured, budget {} ({})",
                    value_text(budget.max),
                    budget.row
                )
            }
        }
        .expect("writing to a string");
        lines.push(line);
    }
    for (key, value) in measured {
        if !budgets.perf.contains_key(key) {
            lines.push(format!(
                "budget: -    {key} {} has no budget",
                value_text(*value)
            ));
        }
    }
    Check {
        lines,
        over,
        missing,
    }
}

/// `value` to 3 decimal places for reading; values are compared and written
/// to JSON as measured.
fn value_text(value: f64) -> String {
    format!("{}", (value * 1000.).round() / 1000.)
}

#[cfg(test)]
#[path = "perf_budgets_tests.rs"]
mod tests;
