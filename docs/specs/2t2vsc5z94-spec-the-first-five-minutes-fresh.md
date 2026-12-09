---
task_uid: "01m8ts9374m88fs32t2vsc5z94"
task: "T444"
rev: 1
type: "docs"
complexity: "m"
criteria:
  - id: "C1"
    text: "docs/decisions/xv8h6aqmft-first-five-minutes.md has, for Rust (a cargo workspace with a library, a binary and #[test]s), Python (a uv project with .venv, a package and pytest tests) and TypeScript (Vite + Vitest), a timestamped timeline of the spec's steps 1 to 8 from launch on a fresh profile (new TENMOKU_STATE_DIR and TENMOKU_CONFIG_DIR, TENMOKU_NO_IPC=1)"
    required: true
    manual: false
  - id: "C2"
    text: "The file records the host, OS, Tenmoku commit, and each tool the steps need (rust-analyzer, pyright or basedpyright, typescript-language-server, codelldb, debugpy, js-debug), present or absent, with versions"
    required: true
    manual: false
  - id: "C3"
    text: "Screenshots are docs/decisions/xv8h6aqmft-*.png, at most 24 and under 2 MB in total, each referenced from the file"
    required: true
    manual: false
  - id: "C4"
    text: "A ranked gap list: for each gap, what the user sees, its severity, steps to reproduce, and a proposed card (title, scope, criteria, linux-ok or Mac) for the lead to file; this lane files none"
    required: true
    manual: false
  - id: "C5"
    text: "A verdict per language against the target: working completion and a passing Run Test with at most one click of guidance, yes or no, and why"
    required: true
    manual: false
  - id: "C6"
    text: "Items that need the Mac (rendering judgements, NSAlert prompts, codelldb on macOS, Metal) are listed for a short Mac pass"
    required: true
    manual: false
---

# Spec: the first five minutes: fresh-install audit of a Rust, Python and TypeScript project, a card per gap (Mac T2120)

# Spec: the first five minutes

USER direction (11-26): open a Rust, Python or TypeScript folder on a fresh install and everything works and
looks right with no setup: highlighting, the language server, completion, tests, the debugger and the theme.
This spec is an audit that files a card per gap; it is not one lane.

## The audit

On a fresh profile (a new `TENMOKU_STATE_DIR` and config dir, `TENMOKU_NO_IPC=1`, no prior install state), for
each of three projects:

- **Rust**: `cargo new` workspace with a library, a binary and a few `#[test]`s.
- **Python**: a `uv` project with a `.venv`, a package and `pytest` tests.
- **TypeScript**: a Vite + Vitest app.

record, with timestamps and screenshots:

1. Launch to first highlighted file; any prompt or toast on the way (trust, grammar install, setup wizard).
2. Language server: found, offered, or missing; how long to ready; what the user is told when it's missing
   (rust-analyzer via rustup, pyright or basedpyright, typescript-language-server).
3. Completion, hover, go to definition, rename, diagnostics in the Problems panel.
4. Interpreter and environment detection (the `.venv`, `node_modules/.bin`).
5. Tests: the test lens appears, Run Test and Debug Test work (cargo, pytest, vitest), results in Runs.
6. Debugger: which adapter it needs (codelldb, debugpy, js-debug), whether it's found, and the guidance if not.
7. Git: Changes panel, gutter marks, blame. Theme and icons on every file shown.
8. Every empty state, error, unstyled pixel or wording that reads as unfinished.

## Deliverable

A decision file with the timeline per language, screenshots, and a ranked gap list; then one card per gap
(the lead files them). Target: each language reaches working completion and a passing Run Test with at most one
click of guidance, and nothing on screen looks unfinished.

## Where it runs

The real app on the Mac (the real-app probe recipe: TENMOKU_NO_IPC=1 and a copied state dir), or on Linux under
Xvfb with the run-fastedit-linux skill for everything that isn't macOS-specific. Rendering judgements on the Mac.

## Implementation notes

- The audit is `docs/decisions/xv8h6aqmft-first-five-minutes.md`, with 24
  screenshots `docs/decisions/xv8h6aqmft-*.png` (1.4 MB in all). It covers
  three Linux passes under Xvfb, one fresh profile per language, then the
  ranked gaps G1 to G27, each with a proposed card. This lane filed none.
- After review round 1, a second pass (2026-12-09, same build) added
  TypeScript step 3 (completion, hover, definition, rename, Problems), Runs
  and Changes, and Rust step 4 (the toolchain rust-analyzer ran). The two
  catch-all cards for wording and visual faults became one card per gap
  (G16 to G27). Three screenshots were swapped for that pass's, keeping 24.
- After review round 2, every card that bundled parts fixable apart was
  split under its number (G4a/b, G5a to c, G6a/b, G7a/b, G9a/b, G11a to c,
  G13a/b, G18a/b, G19a/b), so each proposed card covers one gap.
- Reused: the run-fastedit-linux skill's `driver.sh` as it is, with `FE_BIN`
  pointing at a scratch wrapper that set `TENMOKU_CONFIG_DIR`,
  `TENMOKU_STATE_DIR`, `XDG_CACHE_HOME`, `XDG_DATA_HOME` and
  `TENMOKU_NO_IPC=1`. Screenshots were cropped and recompressed with a
  scratch script in the style of the skill's `xwd2png.py`, because the host
  has no PIL or ImageMagick. Nothing was added to the repo besides the
  decision file and its PNGs.
- Not covered: this lane's request to download Node and uv into a scratch
  folder was refused, so the Python and TypeScript passes ran without uv,
  Node, any Python or TS server, pytest or debugpy. The verdicts (Python no,
  TypeScript no) hold anyway: G1 (the lens's bare `python`) and G2 (no Vitest
  lens) are in the code. But a pass with the tools installed is still owed,
  and it's listed in the decision file with the Mac items.
