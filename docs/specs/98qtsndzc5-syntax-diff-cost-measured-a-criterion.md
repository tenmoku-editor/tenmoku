---
task_uid: "01m9cd6h19zk4zsx98qtsndzc5"
task: "T2426"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo bench -p fe-structural --bench diff runs the cases syntax diff/10k-rust 50 edits, 10k-rust reindent, 10k-rust wrap, 256k-js worst and parse 256k-rust"
    required: true
    manual: false
  - id: "C2"
    text: "PERF.md has a Syntax diff section with machine, commit, load and the fastest sample per case, measured on the M3 Max, and states the Limits defaults chosen"
    required: true
    manual: false
  - id: "C3"
    text: "perf-budgets.toml has [bench] entries for 10k-rust 50 edits, 10k-rust wrap and 256k-js worst at the PERF.md number plus about 20%, and scripts/bench-budgets.sh passes"
    required: true
    manual: false
  - id: "C4"
    text: "Limits::default() makes the 256k-js worst case reach its fallback in under 250 ms; cargo nextest run -p fe-structural passes"
    required: true
    manual: false
---

# Syntax diff cost measured: a criterion bench in fe-structural, a PERF.md row and perf-budgets.toml entries, and Limits defaults set from them

# Syntax diff cost: a criterion bench, a PERF.md row and budgets, Limits tuned

Part 4 of the syntax-aware diff (design-structural-diff.md). The syntax diff runs
off the main thread after every edit in a Syntax-mode diff view, so its cost
decides how soon the view catches up and where it must give up for the line
diff. This card measures it on the M3 Max, writes the numbers into PERF.md, adds
budgets, and sets `Limits::default()` (byte cap, vertex cap) from the numbers.

## What to build

- `crates/fe-structural/benches/diff.rs` (new, criterion, `harness = false`),
  cases named `syntax diff/<case>`:
  - `10k-rust 50 edits`: a generated 10k-row Rust file (functions, structs,
    match arms), the right side with 50 scattered one-token edits;
  - `10k-rust reindent`: the same file with 20 blocks re-indented;
  - `10k-rust wrap`: 20 blocks wrapped in `if` (exercises Dijkstra);
  - `256k-js worst`: two unrelated 256 KiB JS files (the limit path: reports how
    long it takes to hit `GraphLimit`);
  - `parse 256k-rust`: `parse_str` alone, for scale.
- `crates/fe-structural/Cargo.toml`: `criterion` dev-dependency (as
  `crates/fe-project/Cargo.toml` has it) and the `[[bench]]` entry.
- `PERF.md`: a new section "Syntax diff (sd-04)" with machine, commit, load, the
  fastest sample per case and the decision on `Limits` (byte and vertex caps).
- `perf-budgets.toml`: `[bench."syntax diff/10k-rust 50 edits"]`,
  `[bench."syntax diff/10k-rust wrap"]`, `[bench."syntax diff/256k-js worst"]`
  with `fastest_ms` = the PERF.md number + ~20%, rounded, one field per line.
- `crates/fe-structural/src/diff/mod.rs`: `Limits::default()` from the numbers so
  the worst case gives up within 250 ms.

Target: `10k-rust 50 edits` under 50 ms, `256k-js worst` reaching its fallback
under 250 ms. If a target is missed, say so in PERF.md and file the follow-up;
don't raise a budget without a decision file (PERF.md § Budgets).

## Files

- `crates/fe-structural/Cargo.toml`, `Cargo.lock`
- `crates/fe-structural/benches/diff.rs` (new)
- `crates/fe-structural/src/diff/mod.rs`
- `PERF.md`, `perf-budgets.toml`

## Precedent

T816 (a84593d1f): `perf-budgets.toml` format and `scripts/bench-budgets.sh`.
`crates/fe-project/benches/search.rs` and its `[bench."search 10k files/..."]`
budgets for a criterion bench with budgets.

## Reuse

`scripts/bench-budgets.sh` and `scripts/criterion-fastest.jq` as they are. Read
"Bench under load" (compare fastest samples) before measuring.

## Tests

`scripts/bench-budgets.sh` passes with the new entries after
`cargo bench -p fe-structural --bench diff`; `cargo nextest run -p fe-structural`
passes.
