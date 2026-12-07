//! Keystroke-to-frame latency, by stage: a synthesized keystroke goes through
//! the real keymap and input handling into a focused `EditorView`, and is
//! timed until the frame showing its effect has been drawn and presented.
//! The cases and stages are in `harness.rs`: typing in small, 10k-line,
//! 1M-line and parse-pending files, typing with a git diff base
//! (`type/diff-base`) and with 100 carets (`type/100-carets`), and moving the
//! caret.
//!
//! Everything runs headless: GPUI's test window with the real macOS text
//! system and its headless Metal renderer. No window is opened on screen, so
//! a locked screen doesn't matter.
//!
//! Read the numbers against the plan's typing target: keystroke to paint
//! under 4 ms at p50 and 8 ms at p99. Criterion's statistics cover the
//! total; after each case, p50 and p99 of each stage and of the total over
//! its measured samples are printed too. The total's are also written to
//! `percentiles.json` in the case's criterion directory, beside
//! `new/sample.json`, which `scripts/bench-budgets.sh` checks against
//! `perf-budgets.toml`: criterion's samples are batches of keystrokes, so a
//! p99 can't be had from them.
//!
//! Not covered: delivering the OS event (`NSEvent` to GPUI), waiting for
//! vsync, the compositor, scan-out and the GPU's own time, which need a
//! real screen.
//!
//! Run with `cargo bench -p fe-gpui --bench keystroke` (about 20 seconds after
//! the build); `-- --test` runs each case once, and `-- type/small` just one.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use criterion::{Criterion, criterion_group, criterion_main};
use harness::{Harness, STAGES, Sample};

// Shared with the `keystroke_latency` test, which uses the rest.
#[allow(dead_code)]
mod harness;

const SAMPLE_SIZE: usize = 50;

fn benches(c: &mut Criterion) {
    // Text shaping needs the main thread, which a `harness = false` bench has.
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut group = c.benchmark_group("keystroke");
    group.sample_size(SAMPLE_SIZE);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    for case in harness::cases() {
        // Built on first use, so a filtered-out case costs nothing.
        let mut harness = None;
        // One batch per call: criterion's warm-up calls come first, then one
        // call per measured sample.
        let mut batches: Vec<Vec<Sample>> = Vec::new();
        group.bench_function(case.name, |b| {
            let harness = harness.get_or_insert_with(|| {
                // Once the case runs: no result from a run before is left
                // to pair with this run's.
                clear_results(case.name);
                Harness::new(
                    text_system.clone(),
                    gpui_platform::current_headless_renderer,
                    &case,
                )
            });
            b.iter_custom(|iters| {
                let mut batch = Vec::new();
                for _ in 0..iters {
                    let sample = harness
                        .keystroke(case.keys)
                        .unwrap_or_else(|err| panic!("{}: {err:?}", case.name));
                    harness.reset();
                    batch.push(sample);
                }
                let total = batch.iter().map(Sample::total).sum();
                batches.push(batch);
                total
            })
        });
        let measured = batches[batches.len().saturating_sub(SAMPLE_SIZE)..].concat();
        if !measured.is_empty() {
            print_percentiles(case.name, &measured);
        }
        // Only after a measurement: `-- --test` runs each case once.
        if batches.len() >= SAMPLE_SIZE {
            write_percentiles(case.name, &measured);
        }
    }
    group.finish();
}

/// The `p`th percentile of `sorted`, which isn't empty.
fn percentile(sorted: &[Duration], p: usize) -> Duration {
    sorted[(sorted.len() - 1) * p / 100]
}

/// p50 and p99 of each stage and of the total, in milliseconds.
fn print_percentiles(name: &str, samples: &[Sample]) {
    let percentiles = |mut values: Vec<Duration>| {
        values.sort();
        let at = |p: usize| percentile(&values, p).as_secs_f64() * 1e3;
        format!("{:>8.3} {:>8.3}", at(50), at(99))
    };
    eprintln!("{name}: {} samples, ms        p50      p99", samples.len());
    for (stage, label) in STAGES.iter().enumerate() {
        let values = samples
            .iter()
            .map(|sample| sample.stages()[stage])
            .collect();
        eprintln!("  {label:<26}{}", percentiles(values));
    }
    let totals = samples.iter().map(Sample::total).collect();
    eprintln!("  {:<26}{}", "total", percentiles(totals));
    // The editor's own stages: total minus `present`, per sample.
    let editor = samples
        .iter()
        .map(|sample| sample.total() - sample.stages()[STAGES.len() - 1])
        .collect();
    eprintln!("  {:<26}{}", "editor (total-present)", percentiles(editor));
}

/// Criterion's `new` directory for the case.
fn results_dir(name: &str) -> PathBuf {
    criterion_home()
        .join("keystroke")
        .join(name.replace('/', "_"))
        .join("new")
}

/// Removes the case's `sample.json` and `percentiles.json` from a run
/// before, as the case starts: after it, a `sample.json` there is this
/// run's. Criterion copies `new` to `base` only after a run's analysis, so
/// this run is still compared with the last.
fn clear_results(name: &str) {
    let dir = results_dir(name);
    for file in ["sample.json", "percentiles.json"] {
        let path = dir.join(file);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("{name}: couldn't remove {}: {error}", path.display()),
        }
    }
}

/// The total's p50 and p99, in nanoseconds, to
/// `<criterion>/keystroke/<case>/new/percentiles.json`, named by the case's
/// full id as criterion's `benchmark.json` names it, beside the
/// `sample.json` criterion has just written for this run (the case started
/// by removing both). With none (`--discard-baseline`, or a write criterion
/// only logged) the bench fails naming the case. Its `sample_times` are
/// that file's `times`, a second guard: scripts/bench-budgets.sh reads
/// percentiles only beside the sample.json they match.
fn write_percentiles(name: &str, samples: &[Sample]) {
    let mut totals: Vec<Duration> = samples.iter().map(Sample::total).collect();
    totals.sort();
    let dir = results_dir(name);
    let sample = dir.join("sample.json");
    assert!(
        sample.is_file(),
        "{name}: criterion wrote no {} in this run, so its percentiles would pair with none",
        sample.display()
    );
    let times = std::fs::read(&sample)
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|error| error.to_string())
        })
        .and_then(|json| {
            json.get("times")
                .cloned()
                .ok_or_else(|| "no times".to_owned())
        });
    let times =
        times.unwrap_or_else(|error| panic!("{name}: couldn't read {}: {error}", sample.display()));
    let json = serde_json::json!({
        "full_id": format!("keystroke/{name}"),
        "samples": totals.len(),
        "p50_ns": percentile(&totals, 50).as_nanos() as u64,
        "p99_ns": percentile(&totals, 99).as_nanos() as u64,
        "sample_times": times,
    });
    let path = dir.join("percentiles.json");
    if let Err(error) = std::fs::write(&path, format!("{json}\n")) {
        panic!("{name}: couldn't write {}: {error}", path.display());
    }
}

/// Where criterion writes its results: `$CRITERION_HOME`, else
/// `criterion` in `$CARGO_TARGET_DIR` or in the target directory this
/// bench was built into, as criterion finds it.
fn criterion_home() -> PathBuf {
    if let Some(home) = std::env::var_os("CRITERION_HOME") {
        return home.into();
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .or_else(built_into);
    target.unwrap_or_else(|| "target".into()).join("criterion")
}

/// The target directory above this executable
/// (`<target>[/<triple>]/<profile>/deps/keystroke-…`): the one cargo marks
/// with `CACHEDIR.TAG`.
fn built_into() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|dir| dir.join("CACHEDIR.TAG").is_file())
        .map(Path::to_owned)
}

criterion_group!(keystroke, benches);
criterion_main!(keystroke);
