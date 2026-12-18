---
task_uid: "01ma3s85pgkr8x9b5rc5zp2qcd"
task: "T556"
rev: 1
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "docs/decisions/\u003clane\u003e-pdf-renderer-spike.md exists, status proposed with the user as approver, with sections Setup, Sizes, Compile, Speed, Re-parse, Memory, Text, Hostile input, Licences, Verdict and Appendices A and B; every measurement in the plugin viewers record's §7 list is a number with its machine, load, hayro version and wasmtime 48.0.11 named, or is marked not measured with the reason"
    required: true
    manual: false
  - id: "C2"
    text: "The Verdict judges each §7 threshold on its own with its number, pass or fail: .wasm \u003c= 8 MB; median text page at scale 2 \u003c= 150 ms and image page \u003c= 500 ms; peak store \u003c= 256 MiB; text with boxes available; every hostile file (deep nesting, huge image, compression bomb, 60 s seeded mutation run) ends in an error or a limit, never a host failure. On any fail it sets out Q4's two options (PDFium-for-WASI spike, relax that threshold) without choosing"
    required: true
    manual: false
  - id: "C3"
    text: "The harness is not committed: it lives outside the worktree; git show --stat of the landing commit lists only the decision file; Appendix A holds its full source (both Cargo.toml files, the WIT stub, guest and host sources) and the commands, and Appendix B each fixture's source and SHA-256, so the spike reruns from the record"
    required: true
    manual: false
---

# Measure hayro as a WASI viewer component for the PDF plugin: sizes, compile, speed per page, memory, text boxes and hostile files under the plugin limits, in a decision record (V0) (Mac T2577)

# V0: Measure hayro as a WASI viewer component (PDF renderer spike)

## Problem

The plugin viewers design (`docs/decisions/kg1gmjce2n-plugin-viewers.md`, T427 / Mac T1956) was
approved by the user on 2026-12-18 (T2572 records it). Its §7 recommends **hayro** (pure Rust,
Apache-2.0 OR MIT) as the first-party PDF plugin's renderer, but **nothing about it is measured**:
every size and speed cell in §7's survey says "not measured (V0)". §10 row 2 makes this spike the
one card that must run before the PDF plugin card (V9). Q4 was decided as "after V0": if hayro misses
a threshold, the lead brings the numbers to the user with the PDFium-for-WASI and relax-the-threshold
options.

Facts checked while drafting (main 86d2f10ab, 2026-12-18):

- hayro on crates.io is now **0.10.0** (the design read 0.9.0). Pin whatever is latest when you start,
  exactly (`=0.10.0`), and say which.
- The workspace's `Cargo.lock` has **wasmtime 48.0.11** (the design says 48.0.8; it moved).
- `wasm32-wasip2` is installed on the Mac (`rustup target list --installed`); install it on a Linux lane
  if missing.
- House practice for spike records: `docs/decisions/scg7yrj6cd-ruff-wasm-spike.md` (T2471),
  `mh0vr0a5jj-velopack-spike.md`, `36gk6dhf5d-xcuitest-spike.md`: status *proposed*, the user as
  approver. The **uncommitted harness** precedent is plugins stage 3's cost model
  (`docs/decisions/dqsjfernkt-plugins-stage-3.md`, "Appendix A. The measurement harness (not
  committed)"): the full source lives in the record's appendix so anyone can rerun it.

## Change

Write **`docs/decisions/<lane>-pdf-renderer-spike.md`** and nothing else in the repository.

### Where the harness lives (and how it stays out of the commit)

The harness is **not committed** and **not in the worktree**. Put it at
`${XDG_CACHE_HOME:-$HOME/.cache}/fastedit-spikes/pdf-renderer/` (outside the lane), as two Cargo
projects, each its own `[workspace]` with its own lock file:

- `guest/`: a `wasm32-wasip2` component exporting §3's `viewer-session` over a WIT stub that copies
  §3's `viewer-document` and `viewer-session` interfaces verbatim (`guest/wit/viewer.wit`), built on
  `hayro` (and its sibling crates as hayro needs them). `hayro-syntax`'s optional `unsafe` feature stays
  off unless a number shows it matters (then measure both and say so).
- `host/`: a native runner on **wasmtime 48.0.11 exactly** (`wasmtime = "=48.0.11"`, plus
  `wasmtime-wasi` only if the guest needs WASI), configured as kiln-plugin's engine is
  (`kiln/crates/kiln-plugin/src/engine.rs`, `limits.rs`: epoch interruption, store memory limit). Read
  those files and mirror their settings; don't link the lane's crates. It also renders the same
  fixtures natively through hayro for the wasm-vs-native ratio.

Because nothing is under the worktree, `git status` in the lane stays clean except the decision file.
Before `rgt finish`, check `git status --porcelain` lists only that file. The record's **Appendix A**
holds the harness's full source (both `Cargo.toml`s, the WIT stub, guest and host `.rs`, any script)
and the exact commands, so the spike reruns from the record alone.

Build traps from earlier spikes: `~/.cargo/config.toml` may set `build.build-dir`; for a "cold"
compile or size number set both `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` to a fresh dir. Don't
call `linker.define_unknown_imports_as_traps` when WASI is linked: it shadows real WASI imports (T2471).

### What to measure (§7's list)

- **Sizes:** the `.wasm` in release with `opt-level = "s"` and `"z"`, before and after `wasm-opt -Oz`,
  with and without `embed-fonts`; the installed size and the compressed (`.tar.gz` or `.zip`) size.
- **Compile:** cold compile and cached load under the same engine settings, on Linux. Mac numbers only
  if the lead offers a Mac slot; otherwise say "Linux only".
- **Speed** under the session limits (256 MiB store, epoch deadline), median and minimum of 20 runs:
  a text page (one-column paper), a full-page JPEG photo page and a scanned JBIG2 page; each at scale 1
  and 2, as one whole page and as twelve 512-pixel tiles in one `render` call; and natively beside it.
  State the machine and its load (other lanes running inflate numbers: give minimums too).
- **Re-parse cost:** `open` plus first-page time from a cold instance.
- **Memory:** peak store size per fixture and on a 500-page document.
- **Text:** whether glyphs reach hayro's `Device` with their Unicode and boxes, so `layout` is
  possible, or whether the plugin needs its own extraction. Show the code path you checked.
- **Hostile input:** three crafted files (deep nesting, a huge image, a compression bomb) and a 60 s
  seeded mutation run over the fixtures (a loop in the host is enough; cargo-fuzz isn't needed), each
  with how it ends under the limits (error, trap, deadline, memory limit). A host panic or abort is a
  failure.
- **Licences:** `cargo deny check licenses` on the guest's tree with the repo's `deny.toml`
  (`--config <repo>/deny.toml`), result quoted.

Fixtures: take them from hayro's or pdf.js's test corpora, or generate them, and record each one's
source URL or recipe and SHA-256 in the record. Don't commit them.

### The record

Status **proposed**, approver the user. Sections: Setup (versions, machine, load), Sizes, Compile,
Speed, Re-parse, Memory, Text, Hostile input, Licences, **Verdict**, Appendix A (harness source and
commands), Appendix B (fixtures). The Verdict takes §7's pass line one threshold at a time:

- `.wasm` ≤ 8 MB;
- median text page at scale 2 ≤ 150 ms, image page ≤ 500 ms;
- peak store ≤ 256 MiB on the fixtures;
- text with boxes available;
- every hostile file ends in an error or a limit, never a host failure.

Each is pass or fail with its number. If any fails, the Verdict names it and lays out Q4's two options
for the user (a PDFium-for-WASI spike, or relaxing that threshold), without choosing.

Don't edit `kg1gmjce2n-plugin-viewers.md` (T2572 owns it); the lead updates §7 from your record later.
