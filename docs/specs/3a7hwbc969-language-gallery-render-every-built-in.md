---
task_uid: "01m8htk6f15hq6r13a7hwbc969"
task: "T2215"
rev: 1
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-language-gallery passes: the stub-renderer test over three languages finds the index entries, the PNGs, manifest.json and the badge/--check logic"
    required: true
    manual: false
  - id: "C2"
    text: "cargo run -p fe-gpui --example language_gallery -- --out target/language-gallery writes index.html with a card per language in dark and light (run on the Mac, not a gate)"
    required: true
    manual: false
---

# Language gallery: render every built-in and wasm grammar's sample in the editor, in dark and light, into a static page with problem badges (cargo run -p fe-gpui --example language_gallery)

# Language gallery: every supported language's sample, rendered in the editor, as a static page

A person (QA now, the website later) wants to see every supported language highlighted at once, without opening each file.

## Inputs (read these first)
- Wasm grammars: `extensions/grammars/<id>/test/sample.<ext>` (+ `.golden`), the id/name/extensions/licence/packs in `extension.toml`, the upstream in `grammar-source.toml`, the list in `extensions/grammars/registry.toml`.
- Built-in (native) grammars: `crates/fe-syntax/tests/golden/` (one sample per language, `<name>.<ext>`, read by `crates/fe-syntax/src/tests/golden.rs`), plus `crates/fe-syntax/tests/more_languages_samples/`; names from `language_names()` in `crates/fe-syntax/src/language.rs`. A language with a sample in both places is listed once, native first.
- Rendering: the screenshot harness `kiln_platform::screenshots` and `crates/fe-gpui/examples/screenshots/scenes.rs` (`capture`, `render`, `Settle`): an `EditorView` in an offscreen window, gutter on, highlights and injections settled before capture (TESTING.md "Screenshots"). Reuse `capture`'s shape; do not draw by hand. macOS draws with Metal; Linux works through GPUI's headless wgpu context (needs lavapipe), per TESTING.md, which is for looking, not goldens.

## Build
1. New crate `crates/fe-language-gallery` (lib, no GPUI): `collect()` finds the samples and writes a `Manifest` (id, display name, extensions, native or wasm, grammar source URL, licence, sample path, per-theme PNG name); `render_index(&Manifest) -> String` writes a self-contained `index.html` (inline CSS and JS, no CDN, relative `img/<id>.<theme>.png`, `loading="lazy"`): a grid of cards (name, extensions, native/wasm chip, licence, source link), a dark/light toggle that swaps the images, a filter box over name and extension, a warning badge on cards with a problem; and `manifest.json` beside it with the same data. File names are stable (`<id>.<theme>.png`) so the page can be copied to the website unchanged.
2. A `Renderer` trait (`render(&Sample, Theme, size) -> png bytes`); the generator is `generate(&dyn Renderer, opts)`.
3. fe-gpui example `crates/fe-gpui/examples/language_gallery/main.rs`: implements `Renderer` with the screenshot harness (fixed 800x480 logical, default dark and the light editor theme: find the light `EditorTheme` constructor, or add the smallest one if only `default_dark` exists; Menlo pinned on macOS as the goldens do). `cargo run -p fe-gpui --example language_gallery -- --out target/language-gallery [--themes dark,light] [--lang rust,blade] [--check]`. Off macOS and without a Vulkan device, print `skipped` and exit 0, as the other examples do. Output stays under `target/`, never committed.
4. Warnings (QA value): per sample, parse with the language's real driver and record (a) any ERROR/MISSING node, (b) zero highlight spans. Show them as a badge and a "Problems" list at the top of the page. `--check` exits non-zero when a language has a problem that is not listed in a checked-in allowlist `crates/fe-language-gallery/known-problems.toml` (start it with whatever the current run finds, each with a one-line reason); not wired into CI.
5. `scripts/language-gallery.sh` wraps the cargo command (`--open` opens the page), like the other scripts in `scripts/`.
6. TESTING.md: a short "Language gallery" paragraph under Screenshots.

## Tests
Rendering needs the real window, so it is never run by nextest ("cargo test and the gate never render"). `crates/fe-language-gallery/tests/it.rs` (one binary) runs `generate` with a stub `Renderer` (writes a tiny valid PNG) over 3 languages (`--lang`-style filter: one native, one wasm, one with an injection) into a tempdir and checks: index.html lists the three names and extensions, references `img/<id>.dark.png` and `.light.png`, which exist; manifest.json round-trips; no `http://`/`https://` script or stylesheet in the page; a sample with an ERROR node gets the badge and fails `--check` logic, and one in the allowlist does not; every wasm grammar directory with a sample appears in the full manifest (a missing sample is a problem entry, not a panic).

## Out of scope
Samples' content (follow-up card), WebP/size polish, CI wiring, the website copy.

## Implementation notes

- **Reused.** The screenshot harness as kiln's gallery-screenshots uses it
  (`kiln_platform::screenshots::{offscreen_app, Offscreen, Settle}`), so the
  example draws with Metal on macOS and GPUI's headless wgpu context elsewhere;
  `EditorTheme::from_palette` with fe-config's `EditorPalette::fastedit_dark()`
  and `fastedit_light()` (a light palette already existed, so no new
  constructor); `fe_gpui::pane_item::status::language_label` for built-in
  names; `EditorView::set_language` so a sample is drawn as its language
  whatever its path (`gitcommit`); fe-syntax's `register_language`, `Syntax`
  and the `take_missing_languages` loop exactly as `wasm_parity.rs`'s `render`
  does; `fe_fonts::CODE`, which the goldens pin now (the spec's "Menlo" is
  TESTING.md's older wording).
- **Copies to share later (out of scope here).**
  - The example's `capture` (`crates/fe-gpui/examples/language_gallery/main.rs`)
    has the shape of `scenes.rs`'s `capture`
    (`crates/fe-gpui/examples/screenshots/scenes.rs:562`), which is hard-wired to
    `EditorTheme::default_dark` with eleven arguments. One taking an
    `EditorTheme` would serve both.
  - `extension.toml` and `grammar-source.toml` are read with a small serde
    struct (`crates/fe-language-gallery/src/sources.rs`), because fe-registry's
    reader (`crates/fe-registry/src/grammars.rs:593`, `read_manifest`) and the
    app's `ExtensionGrammar` (`crates/fastedit/src/config.rs:277`) are private,
    and `wasm_parity.rs` has its own line parser
    (`crates/fe-syntax/tests/wasm_parity.rs:146`). A public reader in
    fe-registry would serve all of them.
  - Sample discovery follows `wasm_parity.rs`'s `native_sample` and
    `own_samples` (`crates/fe-syntax/tests/wasm_parity.rs:91`, `:110`).
- **ci-test-affected.sh**: a change under `extensions/grammars/` selects only
  fe-syntax and fastedit (`scripts/ci-test-affected.sh:99`); the gallery's
  full-manifest test reads it too, so fe-language-gallery belongs in
  `data_readers`. Out of scope.
- A built-in language without an extension directory lists only
  `Language::first_extension()`: fe-syntax exposes no built-in's full extension
  list. Its licence and source are empty.
- `Renderer::render` takes `&self`, as the spec's `generate(&dyn Renderer, …)`
  implies; the example keeps its app context in a `RefCell`.
- `--check` also fails on `no-module`: without built modules
  (`scripts/build-grammar-wasm.sh`) it can't check the WebAssembly languages.
- Pre-existing, untouched: on this branch `scripts/build-grammar-wasm.sh`'s
  parity check fails for blade, ejs and vue (their goldens differ around a `?`
  in injected PHP and JavaScript).
- **First run (C2, on the Mac):** `cargo run -p fe-gpui --example
  language_gallery -- --out target/language-gallery`, with every module built,
  wrote 128 cards (31 native, 97 wasm) and 256 PNGs, and found no problem, so
  `known-problems.toml` starts empty. Registering the 97 modules takes most of
  a run (minutes under load, in the dev profile).
