# hayro as a WASI viewer component: the PDF renderer spike (V0)

T556 (Mac T2577), lane `5rc5zp2qcd`, 2026-12-18. A spike card: this document is the only
change. It measures what §7 of the plugin viewers record
(`docs/decisions/kg1gmjce2n-plugin-viewers.md`, approved 2026-12-18, T2572) left as "not
measured (V0)", for hayro as the first-party PDF plugin's renderer, and judges §7's pass line.
The lead carries the numbers into §7 later. This record doesn't edit it.

## Status

Status: **proposed**. Approver: **the user**. The Verdict below judges each of §7's thresholds.
One fails (the image page at scale 2, on this machine), so Q4's two options are set out for the
user to choose between. This record doesn't choose.

## Summary

- **Size: pass.** The component is **4.32 MB** (`opt-level = "s"`, both embeds), **3.91 MB**
  after `wasm-opt -Oz`, and **1.84 MB** gzipped, against the 8 MB budget.
- **Text page: pass.** One page of a one-column paper renders in **38–100 ms** (median of 20) at
  scale 2, 3–4× native, against the 150 ms limit.
- **Image pages: JBIG2 passes and JPEG fails, on this machine.** A scanned JBIG2 page takes
  **76–192 ms**. A full-page 3000×3880 JPEG photo, drawn as the 12-tile grid the host asks for,
  takes **293–653 ms** median at scale 2 (four runs), and three of four runs are past 500 ms.
  Natively the same page takes 43–78 ms, so wasm is 6–9× slower. In wasm the decoders and the
  rasterizer run without SIMD, and a `+simd128` build narrows the gap to 4–5×.
- **Memory: pass.** The highest store peak on the fixtures is **42.6 MiB**, and **20.8 MiB**
  after all of a 500-page document, against 256 MiB.
- **Text with boxes: pass.** Every glyph reaches hayro's `Device` with its Unicode and a
  transform, so `layout` is a `Device` of about 100 lines in the plugin. No extraction of its own is needed.
- **Hostile input: pass.** Nine crafted files and two 60 s seeded mutation runs (708 iterations)
  each end in a result, an error, a trap, the deadline or the memory limit. There were no host
  failures.
- **Findings for the lead** (*Findings*): §3's WIT doesn't resolve as written. hayro needs the
  whole file in guest memory, so §3's ranged reads don't save the copy. hayro-interpret always
  turns on hayro-syntax's `unsafe` feature. Vector-heavy figure pages are 11–32× slower than
  native and can take seconds.

## Setup

**Machine.** argon: Intel Xeon E-2386G (6 cores, 12 threads, 3.5 GHz base, 5.1 GHz turbo),
62 GiB RAM, Ubuntu 26.04.1, Linux 7.0.0-48. **Linux only**: no Mac slot was offered, so there
are no Mac numbers.

**Load.** Other lanes were compiling throughout. The load average (1 min) was **13–59** over 12
hardware threads, and each run below states its own. That makes wall-clock numbers noisy, and
the same render varied up to 2× between runs. The bench therefore records the calling thread's
**CPU time** beside wall time (the guest runs on the calling thread). In runs B–D the two
mostly agree within a few percent, so the spread isn't preemption. The likely causes are clock
frequency and SMT sharing, which CPU time doesn't remove. Every table gives **medians and minimums**. The minimum is the better guide
to an idle machine.

**Versions.**

| What | Version |
|---|---|
| Rust | 1.98.1 (the repo's `rust-toolchain.toml`), target `wasm32-wasip2` |
| hayro | **0.10.0**, pinned `=0.10.0`: the latest on crates.io on 2026-12-18 (§7 read 0.9.0) |
| hayro's crates, as resolved | hayro-interpret 0.10.0, hayro-syntax 0.10.0, hayro-font 0.6.0, hayro-cmap 0.1.2, hayro-jbig2 0.5.0, hayro-jpeg2000 0.6.0, hayro-ccitt 0.6.0, hayro-postscript 0.2.0, vello_cpu 0.4.0, vello_common 0.4.0, kurbo 0.13.2, zune-jpeg 0.5.17, pic-scale 0.7.17, fearless_simd 1.3.0, moxcms 0.8.2, skrifa 0.50.0 |
| wit-bindgen (guest) | 0.57.1, as the other first-party plugins |
| wasmtime, wasmtime-wasi (host) | **48.0.11** exactly (`=48.0.11`), the workspace's `Cargo.lock` |
| binaryen (`wasm-opt`) | version_134.a, release tarball, SHA-256 `1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd` |
| wasm-tools | 1.264.0 (`cargo install --locked`) |
| cargo-deny | 0.20.2 |

**The harness** (Appendix A) is two Cargo projects outside the worktree, at
`~/.cache/fastedit-spikes/pdf-renderer/`, each its own workspace with its own lock file:

- `guest/` is a `wasm32-wasip2` component exporting §3's `viewer-session` over a WIT stub
  that copies §3's two interfaces. `src/core.rs` holds everything that touches hayro. `src/lib.rs`
  is the component glue: `open` reads the document through `read` in 16 MiB chunks, `render`
  renders the union of the requested tiles once and cuts it, and `layout` collects glyphs
  through a `Device`. `outline` and links return empty: they aren't on §7's list.
- `host/` runs the component on wasmtime 48.0.11 configured as kiln-plugin's engine
  (`kiln/crates/kiln-plugin/src/engine.rs`, `limits.rs`, `runner.rs`). That means the component
  model and epoch interruption and nothing else changed, an epoch tick every 2 ms, and
  `StoreLimiter`'s limits with memory capped across all the store's memories. The WASI context
  has no preopens, environment or arguments, and is linked with `add_to_linker_async` as
  kiln's is. Calls go through `call_async`, and `define_unknown_imports_as_traps` isn't used.
  A session gets §3's limits rather than the interactive tier's: a **256 MiB** store, and an
  **absolute** epoch deadline of **10 s** for `render` and `layout` and **30 s** for `open`,
  set once at dispatch with no resetting call hook. As in `runner.rs`'s `guarded`, the epoch
  interrupts guest code at the deadline. A call still pending then (waiting on a host import,
  woken on each tick) is dropped, and a call that returns past its deadline counts as overrun.
  This last part came in after review: runs A–D and the compile, re-parse and memory numbers
  were taken with an earlier `guarded` that relied on the epoch alone. The guest's imports never
  suspend, and no call in runs A–D reached its deadline, so their numbers stand. Run A's bench
  would have stopped on one, and runs B–D count lost renders and lost none. The hostile
  and mutation runs were rerun with it. The host `#[path]`-includes the guest's
  `core.rs` to run the same code natively for the ratio. Natively hayro is built at
  `opt-level = 3` with LTO. The guest uses `opt-level = "s"` as the plugins do.

**The measured component** is `measured.wasm`: release, `opt-level = "s"`, fat LTO, one
codegen unit, `strip`, `panic = "abort"`, features `embed-fonts` and `embed-cmaps` (hayro's
defaults). That is how the plugin would ship. SHA-256
`33bafe4b6792060a87516361f912477eb35f7cec8b0b6bb49d878d12fb83ce6b`. Two variants are measured
beside it, for context and not as the plugin's build:

- `s-simd128.wasm` adds `-C target-feature=+simd128`. wasmtime's default config runs wasm SIMD.
- `s-safe-bench.wasm` builds over a copy of hayro-interpret 0.10.0 that doesn't turn on
  hayro-syntax's `unsafe` feature (*Findings*, F3).

**Fixtures** (Appendix B). They are all US Letter (612 × 792 pt), so scale 1 is 612 × 792 px,
a grid of 4 tiles, and scale 2 is 1224 × 1584 px, a grid of 12 tiles (3 × 4, with the edge tiles
cut to the page):

- **Text page:** `attention-1706.03762v7.pdf` (arXiv 1706.03762v7, pdfLaTeX, embedded Type 1
  fonts), page index 1, a one-column page of body text.
- **Photo page:** `perf_images_jpeg_large.pdf` (pdf.js corpus), one page of one 3000 × 3880
  `DCTDecode` image.
- **Scan page:** `perf_codecs_jbig2.pdf` (pdf.js corpus), one page of one 2550 × 3300
  `JBIG2Decode` image (300 dpi).
- **Others:** `tracemonkey.pdf` (pdf.js's two-column paper), `perf_images_scan_bilevel.pdf`
  (mutation input only), `long-500.pdf` (500 generated pages of Helvetica text), and the
  hostile files.

## Sizes

`sizes.zsh` builds each row from a fresh `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR`.
`wasm-opt` works on core modules, so for the "after" columns the core module is linked without
its component wrapping (`-C link-arg=--skip-wit-component`), run through `wasm-opt -Oz`,
wrapped again by `wasm-tools component new` and checked with `wasm-tools validate`. Sizes are
in bytes. Compression is `gzip -9`.

| `opt-level` | Features | Component | Component, `wasm-opt -Oz` | Core module | Core, `wasm-opt -Oz` | Component, gzip | `wasm-opt`ed component, gzip |
|---|---|---|---|---|---|---|---|
| `"s"` | `embed-fonts`, `embed-cmaps` (hayro's defaults) | **4,322,305** | 3,905,844 | 4,350,911 | 3,933,724 | 1,842,999 | 1,817,172 |
| `"s"` | `embed-cmaps` only (no `embed-fonts`) | 4,056,937 | 3,640,501 | 4,085,543 | 3,668,381 | 1,609,502 | 1,582,273 |
| `"s"` | neither | 3,601,135 | 3,194,260 | 3,629,741 | 3,222,140 | 1,275,234 | 1,248,600 |
| `"z"` | `embed-fonts`, `embed-cmaps` (hayro's defaults) | 4,024,231 | 3,616,602 | 4,052,837 | 3,644,482 | 1,746,770 | 1,707,032 |
| `"z"` | `embed-cmaps` only (no `embed-fonts`) | 3,759,048 | 3,351,742 | 3,787,654 | 3,379,622 | 1,513,471 | 1,473,218 |
| `"z"` | neither | 3,307,117 | 2,910,313 | 3,335,723 | 2,938,193 | 1,178,916 | 1,142,124 |

- **Installed size and archives** (`package.zsh`, `results-package.txt`). The test package is a
  plugin directory as V9 would ship it: `extension.toml` (399 bytes, modelled on todos' with
  §2's viewer claim; its keys are V1's, so it stands in for size only), `pdf.wasm`, `LICENSE`
  (the first-party plugins' Apache-2.0 text, 10,280 bytes) and a 195-byte README. Archives are
  `tar | gzip -9 -n` and a deflate-9 zip. tar's mtimes move the `.tar.gz` by tens of bytes
  between runs.

  | Component | Installed (apparent / on disk) | `.tar.gz` | `.zip` |
  |---|---|---|---|
  | as built (`measured.wasm`) | **4,333,179** / 4,345,856 | **1,847,690** | 1,846,828 |
  | after `wasm-opt -Oz` | 3,916,718 / 3,928,064 | 1,819,998 | 1,818,540 |

  kiln-plugin's compiled cache entry adds **10.7 MB** (10,726,808 bytes) in the cache directory,
  outside the plugin's folder. The budget's 16 MB "installed" holds with or without it.
- **What the embeds cost.** At `"s"`, `embed-fonts` (the 14 standard-font substitutes) adds **265,368 bytes**, and
  `embed-cmaps` (the predefined CJK CMaps) adds **455,802**. `"z"` saves about 298 KB (7%) over
  `"s"`. Its speed wasn't measured. Without `embed-fonts`, text in a non-embedded standard font
  doesn't draw (hayro's default resolver returns nothing), so the plugin would have to supply
  those fonts itself. The 500-page fixture is all Helvetica, which is that case.
- **Paths are in the binary.** Panic locations embed each crate's source path, 244 of them
  under the cargo registry. Built from a longer path, the component grows: the empty-cache
  check of `build.zsh` (Appendix A) built `measured.wasm` at 4,352,065 bytes, against 4,322,305
  here. The plugin's own build should use `--remap-path-prefix` for sizes that reproduce
  byte for byte.
- **The variants.** `s-simd128.wasm` is 4,126,961 bytes (1,783,353 gzipped), and
  `s-safe-bench.wasm` is 4,247,797 (1,818,666 gzipped).

## Compile

From `pdf-spike-host compile` (5 runs, load 14.5) on `measured.wasm` (4,322,305 bytes):

| Step | Median | Min |
|---|---|---|
| Cold compile (`Component::new`, cranelift, parallel compilation as the engine defaults) | 6,174 ms | 5,385 ms |
| Cached load (read the 10.7 MB serialized entry, `Component::deserialize`, as `ComponentCache` does) | 9.6 ms | 9.5 ms |
| Instantiate a session (fresh store, `instantiate_async`) | 0.04 ms | 0.04 ms |

That is **0.7–0.8 MB/s** cold on a loaded machine. §7 assumed §5.1's 2–3 MB/s, measured on an
M3 Max. A first open on a busy Linux box costs about **6 s** of compile. Every later open costs
about 10 ms. Mac: not measured (Linux only).

## Speed

**How it is measured** (`bench`, Appendix A). For each fixture, scale (1, 2) and shape (the
whole page as one tile, or the page's 512-pixel grid in one `render` call), there are 20
**cold** renders. Each is the first `render` in a fresh session after its `open`. Then 20
**warm** repeats run in the last session, and the same steps run natively on the same thread.
Times are host-side around `call_async`, so they include lifting the tiles out of the guest.
Medians and minimums are in ms. "Ratio" is wasm cold over native cold, on medians of CPU time
where recorded.

**Runs.** Run A (05:52Z, load 15–16) used an earlier revision of `bench` that recorded wall time
only and had no deadline handling. Its timing code is otherwise the same. Runs B (06:42Z, load
43–59) and C (06:53Z, load 13–40) are `speed.zsh`, which interleaves the three components per
fixture so they see the same load. Run D (07:04Z, load 51) is the photo page alone, 40 runs.

### The thresholds' cases: the measured component, cold, scale 2

| Fixture | Shape | Run A | Run B | Run C | Run D | Native median, runs B / C |
|---|---|---|---|---|---|---|
| Text page | whole | 100.5 / 85.5 | 38.9 / 34.5 | 95.1 / 58.3 | | 10.7 / 23.3 |
| Text page | grid (12) | 65.1 / 60.4 | 38.4 / 36.2 | 61.9 / 56.8 | | 11.8 / 17.2 |
| Photo (JPEG) page | whole | **645.2** / 545.0 | 359.7 / 273.6 | **527.8** / 460.8 | 273.9 / 272.2 | 55.1 / 69.9 |
| Photo (JPEG) page | grid (12) | **653.0** / 520.5 | 292.6 / 274.0 | **509.1** / 479.3 | **517.8** / 303.3 | 46.4 / 67.8 |
| Scan (JBIG2) page | whole | 152.7 / 142.2 | 76.4 / 72.9 | 191.5 / 122.6 | | 18.0 / 39.5 |
| Scan (JBIG2) page | grid (12) | 162.1 / 143.4 | 78.8 / 74.5 | 176.4 / 112.3 | | 18.6 / 32.3 |

Cells are wall median / min (ms). Bold cells are past 500 ms. In runs B–D, CPU time is within
4% of wall time in every cell above, except run C's JBIG2 rows (CPU 130–146 ms median against
wall 176–192 ms). Run C's photo-page medians in CPU time are 505.9 ms (whole) and 491.9 ms (grid),
and run D's grid is 517.5 ms.

### The full matrix, run C (load 13.5–40), the measured component

Cells are wall median / min (ms). The CPU-time columns are in `results-speed-2.txt` and track
wall time except where noted above.

| Fixture | Case (tiles) | wasm cold | wasm warm | native cold | native warm | CPU ratio |
|---|---|---|---|---|---|---|
| Text page | scale 1 whole (1) | 39.0 / 26.9 | 20.0 / 16.6 | 12.6 / 9.3 | 4.5 / 4.3 | 3.1× |
| Text page | scale 1 grid (4) | 30.9 / 28.8 | 33.3 / 18.0 | 10.8 / 9.9 | 7.0 / 6.7 | 2.8× |
| Text page | scale 2 whole (1) | 95.1 / 58.3 | 39.0 / 25.5 | 23.3 / 14.6 | 8.0 / 6.8 | 4.1× |
| Text page | scale 2 grid (12) | 61.9 / 56.8 | 61.7 / 51.8 | 17.2 / 14.4 | 11.6 / 10.9 | 3.6× |
| Photo page | scale 1 whole (1) | 373.3 / 252.2 | 399.0 / 271.8 | 51.7 / 41.1 | 73.0 / 54.7 | 7.2× |
| Photo page | scale 1 grid (4) | 446.1 / 328.5 | 479.3 / 371.9 | 56.9 / 38.1 | 60.9 / 56.2 | 7.8× |
| Photo page | scale 2 whole (1) | 527.8 / 460.8 | 492.9 / 326.6 | 69.9 / 64.4 | 65.6 / 64.1 | 7.4× |
| Photo page | scale 2 grid (12) | 509.1 / 479.3 | 475.8 / 369.0 | 67.8 / 61.9 | 61.4 / 58.6 | 7.3× |
| Scan page | scale 1 whole (1) | 148.5 / 87.8 | 127.8 / 91.9 | 36.1 / 25.1 | 29.1 / 20.6 | 4.0× |
| Scan page | scale 1 grid (4) | 104.8 / 72.5 | 101.9 / 71.1 | 28.5 / 18.5 | 37.8 / 27.8 | 3.9× |
| Scan page | scale 2 whole (1) | 191.5 / 122.6 | 183.4 / 109.5 | 39.5 / 29.4 | 31.2 / 27.1 | 4.4× |
| Scan page | scale 2 grid (12) | 176.4 / 112.3 | 133.6 / 112.0 | 32.3 / 27.5 | 36.1 / 28.9 | 4.2× |

What the matrix shows:

- **wasm vs native.** Text pages run **2.7–4.2×** native in wasm across runs A–C, scans
  **3.7–4.8×**, and the JPEG photo **6.2–8.9×**. The ratio stage 3 didn't measure depends on
  the content.
- **Twelve tiles cost about one page.** The grid renders the union once (§3's batching), so 12
  tiles take about what one whole-page tile takes. The difference is cutting and lifting 12
  results, within the noise here.
- **Warm isn't much cheaper on image pages.** A repeat render of the photo page costs about what
  the first does, so hayro isn't keeping the decoded image between renders. The host's tile
  cache (§3) is what saves repeats.
- **The variants** (scale 2 grid, cold, wall median / min, runs B and C):

  | Fixture | measured | s-simd128 | s-safe-bench |
  |---|---|---|---|
  | Text page | 38.4 / 36.2, 61.9 / 56.8 | 25.8 / 22.5, 60.5 / 42.6 | 59.5 / 50.0, 63.9 / 62.5 |
  | Photo page | 292.6 / 274.0, 509.1 / 479.3 | 226.3 / 176.1, 311.2 / 181.0 | 426.3 / 273.3, 731.9 / 444.1 |
  | Scan page | 78.8 / 74.5, 176.4 / 112.3 | 41.5 / 41.1, 83.4 / 62.3 | 74.4 / 73.9, 78.2 / 76.4 |
  | Figure page (index 13) | 1,643.1 / 1,577.2, 3,105.0 / 1,228.7 | 523.2 / 486.7, 327.4 / 264.2 | 2,329.4 / 1,820.9, 1,098.9 / 1,094.5 |

  `+simd128` cuts the wasm-vs-native CPU ratio to **1.8–2.5×** on text, **2.1–2.4×** on the
  scan, **4.1–5.0×** on the photo and **1.9–3.0×** on the figure page. Dropping `unsafe` has no
  speed effect beyond the noise.

**A vector-heavy page** is the cost §7's thresholds don't cover. Page index 13 of the text
fixture is the paper's attention-visualisation figure: thousands of stroked lines. The measured
component takes **1.07–2.68 s** at scale 2 whole and **1.64–3.11 s** for the grid (median, runs
B and C; 11–32× native, which takes 64–137 ms). In `variants.zsh`'s earlier wall-only run under
load 31, page index 14 at scale 2 passed the **10 s** `render` deadline once. A session would
show that page as failed (§8).

## Re-parse

The cost of §3's rejected one-shot job: a cold instance, `open`, then the page's scale-2 grid
(`reparse`, 20 cold instances each, run A, load 15–16, wall ms, median / min):

| Fixture | Instantiate | `open` | First render | One-shot total | The same render again in the session |
|---|---|---|---|---|---|
| Text page (2.2 MB file) | 0.07 / 0.05 | 2.71 / 2.11 | 58.3 / 42.8 | 60.6 / 45.0 | 43.0 / 28.2 |
| Photo page (1.4 MB) | 0.09 / 0.07 | 1.42 / 1.22 | 569.1 / 493.3 | 570.8 / 494.7 | 561.4 / 467.1 |
| Scan page (10 KB) | 0.08 / 0.06 | 0.10 / 0.07 | 145.8 / 138.4 | 146.0 / 138.6 | 143.9 / 132.0 |
| 500-page document (283 KB), page 0 | 0.07 / 0.06 | 3.46 / 2.06 | 52.4 / 49.5 | 56.0 / 51.6 | 45.9 / 42.0 |

**Re-parsing is cheap for hayro.** Instantiating and `open` cost under 4 ms. `open` includes
copying the file in through `read` and parsing the xref and page tree. A cold render costs
0–15 ms more than a warm one in the same session. So the re-parse cost §3 cited for rejecting
one-shot jobs is small for these files. What one-shot jobs would really cost is interpreting
the whole page **per tile** when tiles are separate jobs: 12 tiles mean 12 interpretations of
the page instead of one. That wasn't measured. The session's other reasons stand: an absolute
deadline, a held store and one call in flight.

## Memory

Peak store size is the largest total linear memory the limiter granted (`memory`: one session,
every page rendered at scale 1 whole, then as its scale-2 grid, then laid out; run A, load 15).
A wasm memory doesn't shrink, so the peak is also what the session holds until it is dropped.

| Fixture | After instantiate | After `open` | Peak, all pages |
|---|---|---|---|
| Text fixture (15 pages, 2.2 MB) | 2.2 MiB | 6.5 MiB | **33.1 MiB** |
| Photo page (1.4 MB) | 2.2 MiB | 5.0 MiB | **42.6 MiB** |
| Scan page (10 KB) | 2.2 MiB | 2.3 MiB | **17.3 MiB** |
| `tracemonkey.pdf` (14 pages, 1.0 MB) | 2.2 MiB | 4.2 MiB | **29.7 MiB** |
| 500-page document | 2.2 MiB | 3.1 MiB | **20.8 MiB** after page 500 (18.4 MiB after 50, 19.8 after 300) |

The 500-page document grows by about 5 KiB a page as hayro's caches fill, since its
`RenderCache` can't be cleared ("TODO: Allow clearing the cache"), so a long session creeps.
At that rate, 256 MiB is far off. The largest peak in the mutation runs was 133.2 MiB, from a
mutated file. The bombs below stop at the limit.

## Text

**Glyphs reach the `Device` with their Unicode and enough to box them, so `layout` is
possible with hayro as it is.** The path, in hayro-interpret 0.10.0:

1. `src/interpret/text.rs`, `append_text_string`: each char code becomes a `PositionedGlyph`
   whose `transform` is the text-space transform (`full_transform()` × 1/1000 × the origin
   displacement × the glyph stretch).
2. `show_glyph_run` calls `Device::draw_glyph_run` for every text rendering mode, `Invisible`
   included ("Invisible text still reaches the device, e.g. for text extraction"), so the OCR
   layer of a scanned PDF arrives too. `DrawProps::transform` is the CTM.
3. `src/font/mod.rs`: `PositionedGlyph` derefs to `Glyph`, whose `as_unicode()` gives a
   `BfString`. For an outline glyph that is hayro-font 0.6.0's `OutlineGlyph::as_unicode`, from
   the font's `ToUnicode` CMap, else its encoding's glyph names. Type 3 glyphs work the same way
   (hayro-font `src/type3.rs:147`). `advance_width()` gives the advance.

The spike's `TextDevice` (`core.rs`) boxes each glyph as `props.transform ×
glyph.transform()` applied to `(0, −200)–(advance, 800)` in glyph units, inventing a space or a
line break between runs (an invented char's box is empty, per §3). On the text page, `layout`
returns all **4,255** chars with boxes in **5.9 ms** in wasm. The text reads "1 Introduction\n
Recurrent neural networks, long short-term memory [13] and gated recurrent [7] neural
networks\n…", and the first box is '1' at x 108.0, y 72.4, 6.0 × 12.0 pt. On `tracemonkey.pdf`
page 0 it returns 5,008 chars in 12.4 ms. The scan page returns 0 chars, so the host labels it
"no text" (§3).

What the plugin still writes itself:

- **Reading order and joining.** Text comes in content-stream order. The plugin decides spaces,
  line breaks and column order (here about 30 lines of heuristics, with no column detection).
- **Box heights** are one em from a fixed descender. hayro doesn't hand the `Device` the font's
  ascent and descent, so selection boxes are approximate.
- **A gap.** Glyphs of a non-embedded, non-standard font shown with non-ASCII codes
  (`TextStateFont::Fallback`, hayro-interpret `src/interpret/text.rs:37`) never reach the `Device`, so that text is missing.
- **Links and the outline** aren't measured. hayro-syntax parses objects, so they are the
  plugin's own walk of `/Annots` and `/Outlines`.

## Hostile input

Each crafted file (Appendix B, `make.py`) is opened in a fresh session, then page 0 is rendered
at scale 1 whole and at scale 2 as its grid, then laid out, until a call ends the session
(`hostile.zsh`, `results-hostile-2.txt`, with the deadline handling above). "Ends" is how the call
that stopped it ended.

| File | What it is | How it ends | Time, peak store |
|---|---|---|---|
| `hostile-deep-arrays.pdf` | The page dictionary holds, inline, an entry 1,000,000 arrays deep | **Result**: `open` returns **0 pages**. Parsing the page dictionary skips that entry, hayro-syntax's skip stops at `MAX_OBJECT_NESTING_DEPTH` (512, `object/array.rs:103`), and the dictionary is dropped. The control, `control-deep-arrays-100.pdf` (depth 100), opens with 1 page and renders. A probe at depths 509–513 (Appendix A) opens 509–511 and drops 512–513, the limit exactly | `open` 7 ms, 6.1 MiB |
| `hostile-deep-content.pdf` | A content stream of 1,000,000 nested `q` and 1,000,000 nested arrays | **Result** | 114–155 ms per call, 23.1 MiB |
| `hostile-deep-forms.pdf` | 100,000 Form XObjects drawing one another in a cycle | **Result**: hayro-interpret stops at `MAX_NESTED_INTERPRETATION_DEPTH` (50 forms deep, `x_object/form.rs:66`) | `open` 35 ms, renders 35–62 ms, 36.2 MiB |
| `hostile-deep-laughs.pdf` | Forms 4 deep, each drawing the next 100 times: 10⁸ rectangles from 2.9 KB | **Deadline**: `render` interrupted at 10,001 ms | 5.9 MiB |
| `hostile-huge-image-flate.pdf` | An RGB image declaring 60000 × 60000 (10.8 GB) over 4 KB of Flate data | **Result**: hayro draws nothing for it, and the page renders | 9–39 ms, 17.1 MiB |
| `hostile-huge-image-jpeg.pdf` | A JPEG header declaring 65500 × 65500 with almost no data | **Trap** (`unreachable`). zune-jpeg's `vec![0; n]` overflows capacity on 32-bit wasm, panics, and `panic = "abort"` aborts (backtrace from the unstripped build). Natively the same file renders. | 0 ms, 2.3 MiB |
| `hostile-bomb-content.pdf` | A content stream inflating to 1 GiB of spaces from 1 MiB | **Memory limit** during `render` | 133 ms, 130.8 MiB |
| `hostile-bomb-image.pdf` | An image whose real Flate data inflates to 768 MiB | **Memory limit** | 128 ms, 130.6 MiB |
| `hostile-bomb-nested.pdf` | Three layers of `/FlateDecode` over 1 GiB of spaces: 722 bytes | **Memory limit** | 69 ms, 131.9 MiB |

The bombs stop at about 131 MiB: the next growth would have passed 256 MiB, and the limiter
refused it. Each ending is one §9 names: an error or result, a trap, the deadline, or the
memory limit. None reached the host. §9 expected deep nesting to overflow the guest's stack.
Instead, hayro's own depth limits end it first, with a result. Natively, with no limits, every
file but `hostile-deep-arrays.pdf` renders page 0, and that one has 0 pages there too.

**Mutation runs** (`fuzz`). In each iteration a fixture is mutated 1–8 times (a bit flip, a
random byte, a deletion, a duplicated chunk, an "interesting" number, a truncation, from a
seeded xorshift64*). Then `open`, a scale-1 render of page 0 and `layout` run in a fresh
session. The whole iteration runs under `catch_unwind`, so a host panic is counted, and the
process's exit status would show an abort.

| Run | Fixtures | Iterations in 60 s | Calls by ending | Host failures | Slowest, peak |
|---|---|---|---|---|---|
| Seed 2577 (09:09Z, load 22) | text, photo, scan, tracemonkey, scan_bilevel | 428 | open: 226 ok, 202 error. render: 226 ok. layout: 226 ok | **0** (exit 0) | 1,752 ms, 38.4 MiB |
| Seed 2578 (09:10Z, load 24) | all 16 fixtures, the hostile ones and the control included | 280 | open: 210 ok, 70 error. render: 163 ok, 16 memory limit, 4 deadline, 5 trap. layout: 163 ok | **0** (exit 0) | 10,003 ms, 133.2 MiB |

These are the reruns with the deadline handling above. The first runs, before it (`run.zsh` and
`results-fuzz-2.txt`: 686 and 217 iterations), also had 0 host failures.

Its limits: the mutator isn't coverage-guided, and most fixtures are Flate-compressed, so
mutations mostly break streams that hayro then skips. These runs show the limits hold. They
don't show hayro is robust: hayro's README itself says there are "still many ways to trigger
timeouts and OOM errors".

## Licences

`cargo deny --config <repo>/deny.toml --target wasm32-wasip2 --features embed-fonts,embed-cmaps
check licenses`, in `guest/`:

```
licenses ok
```

The only diagnostics were 14 warnings: 8 `license-exception-not-encountered` and 6
`license-not-encountered`, allowances in `deny.toml` that this tree doesn't use. None was an
error. `cargo deny list` shows the tree's licences: Apache-2.0 and MIT (hayro's crates are
Apache-2.0 OR MIT), and BSD-3-Clause (brotli and brotli-decompressor, through hayro-cmap, and
alloc-no-stdlib / alloc-stdlib; moxcms, pic-scale and pxfm also offer it). The tree also has
Zlib (zlib-rs, foldhash, and as an option of bytemuck, miniz_oxide and zune-*), Unicode-3.0
(yoke and zerofrom, through skrifa's read-fonts), and Unlicense and 0BSD as alternatives
(memchr, adler2). §7's row stands: compatible.

## Findings for the lead

- **F1. §3's WIT doesn't resolve.** `viewer-session` uses `error` in `render`, `layout` and
  `outline` but only `use`s `viewer-document.{document}`. wit-bindgen fails at `viewer.wit`'s
  `render` line. The stub adds `use kiln:extension/types@1.1.0.{error};` to `viewer-session`
  (marked in Appendix A). Everything else is §3 verbatim.
- **F2. The whole file is in guest memory.** hayro-syntax's `Pdf::new` takes the file as one
  `PdfData` (an `Arc<dyn AsRef<[u8]>>`), so the plugin reads the file through `read` into one
  buffer. §3's "ranged reads, so a 2 GB PDF is never copied whole" holds at the boundary, not
  in the guest: the file's size counts against the session's 256 MiB, so a PDF of a few hundred
  MB can't open. Where exactly it stops wasn't measured. wasm32 can't address past 4 GiB anyway. The spike's `open` fails such a
  file early with `unsupported` (`try_reserve_exact`).
- **F3. `unsafe` can't stay off.** hayro-interpret 0.10.0's manifest enables hayro-syntax's
  features `["std", "images", "unsafe"]` unconditionally. That brings in zlib-rs, memchr and
  the SIMD paths of hayro-jbig2, hayro-jpeg2000 and zune-jpeg. The plugin can't leave it off
  without patching hayro-interpret (`build.zsh` patches a copy to measure it). It saves 74 KB
  and changes no speed beyond the noise. Inside wasm, an `unsafe` bug corrupts only the guest's
  own linear memory, which the sandbox already contains (§9).
- **F4. Vector-heavy pages are the real speed risk.** They are 11–32× native in wasm and take
  seconds at scale 2 (*Speed*), close enough to the 10 s deadline to reach it under load. §7's
  thresholds measure a text page and an image page, which don't catch this.
- **F5. A guest panic is a trap.** With `panic = "abort"`, any panic in hayro or its decoders
  kills the session (`hostile-huge-image-jpeg.pdf`). §3 and §8 already handle a trapped session:
  it is dropped and reopened, and the page shows as failed. That is how it ends, not a host
  failure. But a file that renders natively can end the session in wasm, where 32-bit sizes
  overflow and 64-bit ones don't.
- **F6. Cold compile is slower than §7 assumed:** 0.7–0.8 MB/s here under load, against
  2–3 MB/s. That means about 6 s on first open for a 4.3 MB component.

## Verdict

§7's pass line, one threshold at a time, for the measured component on argon:

| Threshold | Number | Result |
|---|---|---|
| `.wasm` ≤ 8 MB | **4.32 MB** as built (`opt-level = "s"`, both embeds), 3.91 MB after `wasm-opt -Oz`. The largest row in *Sizes* is 4.32 MB, the smallest 2.91 MB (`"z"`, no embeds, `wasm-opt`) | **Pass** |
| Median text page at scale 2 ≤ 150 ms | **38.4–65.1 ms** for the 12-tile grid, **38.9–100.5 ms** for the whole page (median of 20, runs A–C) | **Pass** |
| Median image page at scale 2 ≤ 500 ms | Scanned JBIG2 page: **76.4–191.5 ms**, a pass. Full-page JPEG photo, 12-tile grid: wall medians of **292.6, 509.1, 517.8 and 653.0 ms** in runs B, C, D and A (CPU 289.4, 491.9 and 517.5 ms in B–D). The whole page: 273.9–645.2 ms. Three of four grid medians and two of four whole-page medians are past 500 ms. Minimums: 272–545 ms. | **Fail** (the JPEG page, on this machine) |
| Peak store ≤ 256 MiB on the fixtures | **42.6 MiB** (photo page). 33.1 MiB for the 15-page paper and 20.8 MiB after 500 pages | **Pass** |
| Text with boxes available | Every glyph reaches `Device::draw_glyph_run` with `as_unicode()` and its transform. `layout` returns 4,255 chars and boxes in 5.9 ms | **Pass** |
| Every hostile file ends in an error or a limit, never a host failure | The 9 crafted files end in a result (4), the deadline (1), a trap (1) or the memory limit (3). Two 60 s seeded mutation runs (708 iterations, the second over all 16 fixtures) end every call in a result, an error, a trap, the deadline or the memory limit, with 0 host failures | **Pass** |

**The fail is the photo page.** Native hayro draws it in 43–78 ms. In wasm the page's decoders and the
rasterizer run without SIMD, and the page takes 6–9× as long, which puts the median on
either side of 500 ms depending on the machine's load. Q4 (decided "after V0") gives the user
two options, set out here without a choice:

1. **Spike PDFium for WASI.** A C++ port of PDFium to `wasm32-wasip2` with wasi-sdk (no
   threads, no exceptions). It would be measured against this same harness, fixtures and pass
   line, so its numbers compare row for row. It is the bigger card (§7's survey), and the
   wasm-vs-native gap for image decoding would need measuring there too: PDFium's
   libjpeg-turbo would likely lose its native SIMD paths as well (not measured).
2. **Relax the image-page threshold.** Set it at what hayro shows on the image page at
   scale 2: medians of **293–653 ms** (12-tile grid) on argon under load, minimums of
   **274–521 ms**. Keep hayro, with the other five thresholds passed as above.

For either option, and not as a third: the same build with `-C target-feature=+simd128` drew
the photo page's grid in **226.3 ms** (run B) and **311.2 ms** (run C) median, and the figure
page in 327–523 ms (*Speed*, the variants). wasmtime runs wasm SIMD by default.

## Appendix A. The measurement harness (not committed)

The harness lives outside the worktree, at `~/.cache/fastedit-spikes/pdf-renderer/` (`$H`
below). It is two Cargo projects, each its own `[workspace]` with its own `Cargo.lock`, plus
the scripts that drive them. Nothing of it is in the repository. These are its full sources. With
them and Appendix B, the spike reruns from this record.

```
$H/
  guest/   rust-toolchain.toml  Cargo.toml  Cargo.lock  wit/viewer.wit
           wit/deps/kiln-extension/types.wit  src/lib.rs  src/core.rs
  host/    rust-toolchain.toml (the same as guest's)  Cargo.toml  Cargo.lock  src/main.rs
  build.zsh  sizes.zsh  package.zsh  run.zsh  speed.zsh  variants.zsh  hostile.zsh
  fixtures/  make.py, and the fixtures (Appendix B)
  vendor/    hayro-interpret-0.10.0 without `unsafe` (made by build.zsh)
  tools/     binaryen, wasm-tools
  out/       components, results-*.txt
```

### Commands, in the order they ran

```zsh
H=~/.cache/fastedit-spikes/pdf-renderer
# Tools. binaryen's release tarball (checked against its .sha256), in a directory of its own.
mkdir -p $H/tools/binaryen && cd $H/tools
curl -fLO https://github.com/WebAssembly/binaryen/releases/download/version_134.a/binaryen-version_134.a-x86_64-linux.tar.gz
curl -fLO https://github.com/WebAssembly/binaryen/releases/download/version_134.a/binaryen-version_134.a-x86_64-linux.tar.gz.sha256
sha256sum binaryen-version_134.a-x86_64-linux.tar.gz   # 1d36402f…46f6dd, as the .sha256 says
tar -xzf binaryen-version_134.a-x86_64-linux.tar.gz -C binaryen
cd $H/host && cargo install wasm-tools@1.264.0 --locked --root $H/tools/wasm-tools
# Fixtures: Appendix B.
# The components (out/measured.wasm, out/s-simd128.wasm, out/s-safe-bench.wasm, out/debug/).
# It fetches the guest's locked dependencies first, so it runs from an empty cargo cache: it
# was checked that way, with CARGO_HOME set to an empty directory and a fresh copy of guest/.
$H/build.zsh
# The runner, from its lock file.
cd $H/host && CARGO_TARGET_DIR=$H/target-host CARGO_BUILD_BUILD_DIR=$H/target-host/build cargo build --release --locked
P=$H/target-host/release/pdf-spike-host
# Compile, run A's bench, re-parse, memory, text, hostile files, the seed-2577 mutation run.
# (Run A used an earlier revision of `bench`: wall time only, no deadline handling.)
$H/run.zsh $H/out/measured.wasm 20 | tee $H/out/results-1.txt
# The first variants run, and pages 12-14 of the text fixture (wall time only, as run A).
$H/variants.zsh 20 | tee $H/out/results-variants.txt
# Runs B and C.
$H/speed.zsh 20 > $H/out/results-speed.txt
$H/speed.zsh 20 > $H/out/results-speed-2.txt
# Run D.
$P bench $H/out/measured.wasm $H/fixtures/perf_images_jpeg_large.pdf 0 40
# The first seed-2578 mutation run over every fixture (results-fuzz-2.txt), superseded below.
$P fuzz $H/out/measured.wasm 60 2578 $H/fixtures/*.pdf
# Sizes, then the installed directory and its archives, for the built and the wasm-opt'ed component.
$H/sizes.zsh
$H/package.zsh <repo>
$H/package.zsh <repo> $H/out/s-embed-fonts+embed-cmaps.opt.wasm
# After the review's deadline fix (the host rebuilt as above): every crafted file and the
# control, each natively, the huge JPEG's trap backtrace, and both mutation runs
# (results-hostile-2.txt).
$H/hostile.zsh > $H/out/results-hostile-2.txt
# The nesting limit's edge: depths 509-513 of make.py's deep_arrays, natively.
cd $(mktemp -d) && python3 -I -c "
import importlib.util
spec = importlib.util.spec_from_file_location('make', '$H/fixtures/make.py')
m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
for d in (509, 510, 511, 512, 513): open(f'd{d}.pdf', 'wb').write(m.deep_arrays(d))
" && for d in 509 510 511 512 513; do $P native d$d.pdf; done
# prints (pages, page 0's render): (1, Some(Ok(1))) for 509-511, (0, None) for 512 and 513
# Licences.
cd $H/guest
cargo deny --config <repo>/deny.toml --target wasm32-wasip2 --features embed-fonts,embed-cmaps check licenses
cargo deny --target wasm32-wasip2 --features embed-fonts,embed-cmaps list --layout license
```

### `guest/rust-toolchain.toml`

```toml
[toolchain]
channel = "1.98.1"
profile = "minimal"
targets = ["wasm32-wasip2"]
```

### `guest/Cargo.toml`

```toml
[package]
name = "pdf-spike-guest"
version = "0.1.0"
edition = "2024"
license = "Apache-2.0"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
hayro = { version = "=0.10.0", default-features = false }
wit-bindgen = "0.57"

[features]
default = []
embed-fonts = ["hayro/embed-fonts"]
embed-cmaps = ["hayro/embed-cmaps"]

[profile.release]
opt-level = "s"
strip = true
lto = true
codegen-units = 1
panic = "abort"

[workspace]
```

### `guest/wit/viewer.wit`

```wit
// fastedit:editor@1.1.0 (preview): the host side, imported by a viewer session.
// The two interfaces are copied verbatim from §3 of docs/decisions/kg1gmjce2n-plugin-viewers.md;
// only the package line, the world and one `use` in viewer-session (marked) are the spike's.
package fastedit:editor@1.1.0;

interface viewer-document {
    use kiln:extension/types@1.1.0.{error};
    /// The opened file, and only it. Ranged reads, so a 2 GB PDF is never copied whole.
    resource document {
        len: func() -> u64;
        /// At most 16 MiB from `offset`; fewer at the end.
        read: func(offset: u64, len: u32) -> result<list<u8>, error>;
        /// The file's name, such as `paper.pdf`: never its path.
        name: func() -> string;
        /// True once the host has dropped the request this call serves (§3, cancellation).
        cancelled: func() -> bool;
    }
}

// Exported by the plugin; runs in the viewer session's store.
interface viewer-session {
    // Not in §3: `render`, `layout` and `outline` name `error`, which §3's viewer-session
    // doesn't import, so the WIT doesn't resolve without this line.
    use kiln:extension/types@1.1.0.{error};
    use viewer-document.{document};
    /// Page geometry in points (1/72 in), after the page's rotation.
    record page-size { width: f32, height: f32 }
    record document-info { pages: list<page-size>, title: option<string> }
    variant open-error { needs-password, wrong-password, unsupported(string), malformed(string) }
    /// Device pixels within a page rendered at `scale` (pixels per point).
    record rect { x: f32, y: f32, width: f32, height: f32 }
    /// Premultiplied RGBA8, row-major, `width * height * 4` bytes.
    record tile { width: u32, height: u32, rgba: list<u8> }
    variant link-target { uri(string), page(tuple<u32, f32, f32>) }  // page, x, y in points
    record link { area: rect, target: link-target }                  // in points
    /// `text` in reading order; `boxes[i]` is char `i`'s box in points (empty for a space it invented).
    record page-layout { text: string, boxes: list<rect>, links: list<link> }
    record outline-item { title: string, page: u32, depth: u32 }

    open: func(doc: document, password: option<string>) -> result<document-info, open-error>;
    /// One page, several tiles at one scale: a plugin may render their union once.
    render: func(page: u32, scale: f32, tiles: list<rect>) -> result<list<tile>, error>;
    layout: func(page: u32) -> result<page-layout, error>;
    outline: func() -> result<list<outline-item>, error>;
}

world viewer {
    import viewer-document;
    export viewer-session;
}
```

### `guest/wit/deps/kiln-extension/types.wit`

```wit
// The stub of kiln:extension@1.1.0's `types` the viewer interfaces use: only `error`,
// copied from kiln/crates/kiln-plugin/wit/types.wit.
package kiln:extension@1.1.0;

interface types {
    variant error {
        unimplemented(string),
        denied(string),
        not-found(string),
        invalid-argument(string),
        conflict(string),
        failed(string),
    }
}
```

### `guest/src/lib.rs`

```rust
//! The spike's viewer session: §3's `viewer-session` over hayro, for wasm32-wasip2.

mod core;

use std::cell::RefCell;

wit_bindgen::generate!({ world: "viewer", path: "wit", generate_all });

use exports::fastedit::editor::viewer_session::{
    DocumentInfo, Guest, Link, OpenError, OutlineItem, PageLayout, PageSize, Rect, Tile,
};
use fastedit::editor::viewer_document::Document;
use kiln::extension::types::Error;

thread_local! {
    static DOC: RefCell<Option<core::Doc>> = const { RefCell::new(None) };
}

/// The most one `read` returns (§3).
const CHUNK: u64 = 16 << 20;

struct Session;

impl Guest for Session {
    fn open(doc: Document, password: Option<String>) -> Result<DocumentInfo, OpenError> {
        let len = doc.len();
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len as usize)
            .map_err(|_| OpenError::Unsupported(format!("{len} bytes won't fit")))?;
        let mut offset = 0;
        while offset < len {
            let chunk = doc
                .read(offset, CHUNK.min(len - offset) as u32)
                .map_err(|e| OpenError::Malformed(format!("read: {e:?}")))?;
            if chunk.is_empty() {
                break;
            }
            offset += chunk.len() as u64;
            bytes.extend_from_slice(&chunk);
        }
        let opened = core::open(bytes, password.as_deref()).map_err(|e| match e {
            core::OpenError::NeedsPassword => OpenError::NeedsPassword,
            core::OpenError::WrongPassword => OpenError::WrongPassword,
            core::OpenError::Unsupported(m) => OpenError::Unsupported(m),
            core::OpenError::Malformed(m) => OpenError::Malformed(m),
        })?;
        let info = DocumentInfo {
            pages: opened
                .page_sizes()
                .into_iter()
                .map(|(width, height)| PageSize { width, height })
                .collect(),
            title: opened.title(),
        };
        DOC.with(|d| *d.borrow_mut() = Some(opened));
        Ok(info)
    }

    fn render(page: u32, scale: f32, tiles: Vec<Rect>) -> Result<Vec<Tile>, Error> {
        with_doc(|doc| {
            let tiles: Vec<core::R> = tiles
                .iter()
                .map(|t| core::R { x: t.x, y: t.y, w: t.width, h: t.height })
                .collect();
            doc.render(page, scale, &tiles)
                .map(|tiles| {
                    tiles
                        .into_iter()
                        .map(|t| Tile { width: t.width, height: t.height, rgba: t.rgba })
                        .collect()
                })
                .map_err(Error::InvalidArgument)
        })
    }

    fn layout(page: u32) -> Result<PageLayout, Error> {
        with_doc(|doc| {
            let (text, boxes) = doc.layout(page).map_err(Error::InvalidArgument)?;
            Ok(PageLayout {
                text,
                boxes: boxes
                    .into_iter()
                    .map(|r| Rect { x: r.x, y: r.y, width: r.w, height: r.h })
                    .collect(),
                links: Vec::<Link>::new(),
            })
        })
    }

    /// Not measured by the spike: an empty outline.
    fn outline() -> Result<Vec<OutlineItem>, Error> {
        Ok(Vec::new())
    }
}

fn with_doc<T>(f: impl FnOnce(&core::Doc) -> Result<T, Error>) -> Result<T, Error> {
    DOC.with(|d| match &*d.borrow() {
        Some(doc) => f(doc),
        None => Err(Error::Failed("not open".into())),
    })
}

export!(Session);
```

### `guest/src/core.rs`

```rust
//! What the guest does with hayro, free of the component model, so the host can run the same
//! code natively for the wasm-vs-native ratio (`#[path]`-included by host/src/main.rs).

use std::sync::Arc;

use hayro::hayro_interpret::font::Glyph;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::kurbo::{Affine, BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};

/// An opened document. The `Pdf` is leaked so the caches can borrow it for `'static`: a viewer
/// session opens one document and is dropped with its store.
pub struct Doc {
    pub pdf: &'static Pdf,
    cache: RenderCache<'static>,
    text_cache: InterpreterCache<'static>,
    settings: InterpreterSettings,
}

pub enum OpenError {
    NeedsPassword,
    WrongPassword,
    Unsupported(String),
    Malformed(String),
}

/// A rectangle: device pixels for tiles, points for text boxes.
#[derive(Clone, Copy, Debug)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct TileOut {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The most bytes one `render` may return (§3's result bound).
const MAX_RESULT: u64 = 16 << 20;

pub fn open(bytes: Vec<u8>, password: Option<&str>) -> Result<Doc, OpenError> {
    let data = Arc::new(bytes);
    let pdf = match Pdf::new_with_password(data, password.unwrap_or("")) {
        Ok(pdf) => pdf,
        // hayro_syntax doesn't export `DecryptionError`: its message tells the cases apart.
        Err(LoadPdfError::Decryption(e)) if e.to_string() == "missing or incorrect password" => {
            return Err(if password.is_some() {
                OpenError::WrongPassword
            } else {
                OpenError::NeedsPassword
            });
        }
        Err(LoadPdfError::Decryption(e)) => return Err(OpenError::Unsupported(e.to_string())),
        Err(e) => return Err(OpenError::Malformed(e.to_string())),
    };
    let pdf: &'static Pdf = Box::leak(Box::new(pdf));
    Ok(Doc {
        pdf,
        cache: RenderCache::new(),
        text_cache: InterpreterCache::new(),
        settings: InterpreterSettings::default(),
    })
}

impl Doc {
    /// Each page's size in points, after its rotation.
    pub fn page_sizes(&self) -> Vec<(f32, f32)> {
        self.pdf.pages().iter().map(|p| p.render_dimensions()).collect()
    }

    pub fn title(&self) -> Option<String> {
        let title = self.pdf.metadata().title.as_ref()?;
        Some(String::from_utf8_lossy(title).into_owned())
    }

    /// Renders the union of `tiles` once and cuts it into them.
    pub fn render(&self, page: u32, scale: f32, tiles: &[R]) -> Result<Vec<TileOut>, String> {
        let page = self
            .pdf
            .pages()
            .get(page as usize)
            .ok_or_else(|| format!("no page {page}"))?;
        if !(scale.is_finite() && scale > 0.0 && scale <= 64.0) {
            return Err(format!("bad scale {scale}"));
        }
        if tiles.is_empty() {
            return Ok(Vec::new());
        }
        let mut total: u64 = 0;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for t in tiles {
            if !(t.x.is_finite() && t.y.is_finite() && t.w >= 1.0 && t.h >= 1.0) {
                return Err(format!("bad tile {t:?}"));
            }
            total += t.w as u64 * t.h as u64 * 4;
            x0 = x0.min(t.x.floor());
            y0 = y0.min(t.y.floor());
            x1 = x1.max((t.x + t.w).ceil());
            y1 = y1.max((t.y + t.h).ceil());
        }
        if total > MAX_RESULT {
            return Err(format!("{total} bytes of tiles, past {MAX_RESULT}"));
        }
        let (uw, uh) = ((x1 - x0) as u32, (y1 - y0) as u32);
        if uw > u16::MAX as u32 || uh > u16::MAX as u32 {
            return Err(format!("union {uw}x{uh} too large"));
        }
        let mut ctx = RenderContext::new(uw as u16, uh as u16);
        let transform = Affine::translate((-x0 as f64, -y0 as f64))
            * Affine::scale(scale as f64)
            * page.initial_transform(true).to_kurbo();
        render_into(
            page,
            &self.cache,
            &self.settings,
            &RenderSettings::default(),
            &mut ctx,
            transform,
        );
        ctx.flush();
        let mut pixmap = Pixmap::new(uw as u16, uh as u16);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        drop(ctx);
        let src = pixmap.data_as_u8_slice();
        let stride = uw as usize * 4;
        Ok(tiles
            .iter()
            .map(|t| {
                let (w, h) = (t.w as usize, t.h as usize);
                let (ox, oy) = ((t.x.floor() - x0) as usize, (t.y.floor() - y0) as usize);
                let mut rgba = Vec::with_capacity(w * h * 4);
                for row in 0..h {
                    let start = (oy + row) * stride + ox * 4;
                    rgba.extend_from_slice(&src[start..start + w * 4]);
                }
                TileOut {
                    width: w as u32,
                    height: h as u32,
                    rgba,
                }
            })
            .collect())
    }

    /// The page's text and each char's box in points, from the glyphs hayro's interpreter hands
    /// a `Device`: no extraction of our own beyond joining runs into lines.
    pub fn layout(&self, page: u32) -> Result<(String, Vec<R>), String> {
        let page = self
            .pdf
            .pages()
            .get(page as usize)
            .ok_or_else(|| format!("no page {page}"))?;
        let (w, h) = page.render_dimensions();
        let transform = page.initial_transform(true).to_kurbo();
        let mut context = Context::new(
            transform,
            Rect::new(0.0, 0.0, w as f64, h as f64),
            &self.text_cache,
            page.xref(),
            self.settings.clone(),
        );
        let mut device = TextDevice::default();
        interpret_page(page, &mut context, &mut device);
        Ok((device.text, device.boxes))
    }
}

/// Collects glyphs with their Unicode and box, inventing a space or a line break between runs
/// the way a simple extractor does (an invented char's box is empty, per §3).
#[derive(Default)]
pub struct TextDevice {
    pub text: String,
    pub boxes: Vec<R>,
    last: Option<Rect>,
}

const EMPTY: R = R {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
};

impl TextDevice {
    fn glyph(&mut self, unicode: &str, bbox: Rect) {
        if let Some(last) = self.last {
            let line = last.height().max(bbox.height()).max(1.0);
            if (bbox.y1 - last.y1).abs() > line * 0.5 {
                self.text.push('\n');
                self.boxes.push(EMPTY);
            } else if bbox.x0 - last.x1 > line * 0.15 {
                self.text.push(' ');
                self.boxes.push(EMPTY);
            }
        }
        let r = R {
            x: bbox.x0 as f32,
            y: bbox.y0 as f32,
            w: bbox.width() as f32,
            h: bbox.height() as f32,
        };
        for c in unicode.chars() {
            self.text.push(c);
            self.boxes.push(r);
        }
        self.last = Some(bbox);
    }
}

impl<'a> Device<'a> for TextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let Some(unicode) = glyph.as_unicode() else {
                continue;
            };
            let unicode = match unicode {
                hayro::hayro_interpret::hayro_cmap::BfString::Char(c) => c.to_string(),
                hayro::hayro_interpret::hayro_cmap::BfString::String(s) => s,
            };
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            }
            .unwrap_or(500.0) as f64;
            // Glyph space is 1000 units per em; a box from the descender to the ascender.
            let bbox = (props.transform * glyph.transform())
                .transform_rect_bbox(Rect::new(0.0, -200.0, advance, 800.0));
            self.glyph(&unicode, bbox);
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
```

### `host/Cargo.toml`

```toml
[package]
name = "pdf-spike-host"
version = "0.1.0"
edition = "2024"
license = "Apache-2.0"
publish = false

[dependencies]
# As the workspace pins them (Cargo.toml [workspace.dependencies]), plus kiln-plugin's `call-hook`.
wasmtime = { version = "=48.0.11", default-features = false, features = ["component-model", "cranelift", "runtime", "std", "call-hook"] }
wasmtime-wasi = "=48.0.11"
tokio = { version = "1", features = ["rt"] }
# Thread CPU time (clock_gettime(CLOCK_THREAD_CPUTIME_ID)) beside wall time, for a loaded machine.
libc = "0.2"
# The native side of the wasm-vs-native ratio: the same core.rs, the same hayro.
hayro = { version = "=0.10.0" }

[profile.release]
lto = true
codegen-units = 1

[workspace]
```

### `host/src/main.rs`

```rust
//! The spike's runner: hosts the guest component on wasmtime 48.0.11 configured as
//! kiln-plugin's engine (kiln/crates/kiln-plugin/src/engine.rs, limits.rs, runner.rs), under a
//! viewer session's limits (§3 of kg1gmjce2n-plugin-viewers.md), and runs the same core.rs
//! natively for the ratio. Usage: see `usage()`.

#[path = "../../guest/src/core.rs"]
#[allow(dead_code)]
mod core;

use std::{
    env, fs,
    future::poll_fn,
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    pin::pin,
    sync::{Arc, Mutex, PoisonError},
    task::{Poll, Waker},
    thread,
    time::{Duration, Instant},
};

use wasmtime::{
    Config, Engine, ResourceLimiter, Store, StoreLimits, StoreLimitsBuilder, Trap, UpdateDeadline,
    component::{Component, Linker, Resource, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

wasmtime::component::bindgen!({
    world: "viewer",
    path: "../guest/wit",
    with: { "fastedit:editor/viewer-document.document": DocHandle },
    exports: { default: async },
});

use exports::fastedit::editor::viewer_session::{OpenError, Rect};
use kiln::extension::types::Error as GuestError;

/// kiln-plugin's EPOCH.
const EPOCH: Duration = Duration::from_millis(2);
/// §3's session memory: `background.memory`'s default.
const MEMORY_BYTES: usize = 256 << 20;
/// §3's absolute deadlines from dispatch.
const OPEN_DEADLINE: Duration = Duration::from_secs(30);
const CALL_DEADLINE: Duration = Duration::from_secs(10);
/// limits.rs's StoreLimiter constants.
const MAX_INSTANCES: usize = 64;
const MAX_TABLES: usize = 64;
const MAX_MEMORIES: usize = 16;
const MAX_TABLE_ELEMENTS: usize = 1 << 18;
const TILE: f32 = 512.0;

pub struct DocHandle {
    bytes: Arc<Vec<u8>>,
    name: String,
}

/// limits.rs's StoreLimiter (memory capped across all the store's memories), noting the peak.
struct Limiter {
    limits: StoreLimits,
    used: usize,
    peak: usize,
    refused: bool,
}

impl Limiter {
    fn new() -> Self {
        Self {
            limits: StoreLimitsBuilder::new()
                .memory_size(MEMORY_BYTES)
                .table_elements(MAX_TABLE_ELEMENTS)
                .instances(MAX_INSTANCES)
                .tables(MAX_TABLES)
                .memories(MAX_MEMORIES)
                .build(),
            used: 0,
            peak: 0,
            refused: false,
        }
    }
}

impl ResourceLimiter for Limiter {
    fn memory_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        let used = self.used.saturating_sub(current).saturating_add(desired);
        let allowed = used <= MEMORY_BYTES && self.limits.memory_growing(current, desired, maximum)?;
        if allowed {
            self.used = used;
            self.peak = self.peak.max(used);
        } else {
            self.refused = true;
        }
        Ok(allowed)
    }
    fn memory_grow_failed(&mut self, _: wasmtime::Error) -> wasmtime::Result<()> {
        self.refused = true;
        Ok(())
    }
    fn table_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        let allowed = self.limits.table_growing(current, desired, maximum)?;
        self.refused |= !allowed;
        Ok(allowed)
    }
    fn instances(&self) -> usize {
        self.limits.instances()
    }
    fn tables(&self) -> usize {
        self.limits.tables()
    }
    fn memories(&self) -> usize {
        self.limits.memories()
    }
}

struct Data {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: Limiter,
    deadline: Option<Instant>,
    timed_out: bool,
}

impl WasiView for Data {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl fastedit::editor::viewer_document::Host for Data {}
impl kiln::extension::types::Host for Data {}

impl fastedit::editor::viewer_document::HostDocument for Data {
    fn len(&mut self, doc: Resource<DocHandle>) -> u64 {
        self.table.get(&doc).map(|d| d.bytes.len() as u64).unwrap_or(0)
    }
    fn read(&mut self, doc: Resource<DocHandle>, offset: u64, len: u32) -> Result<Vec<u8>, GuestError> {
        let d = self.table.get(&doc).map_err(|e| GuestError::Failed(e.to_string()))?;
        let len = len.min(16 << 20) as u64;
        let start = offset.min(d.bytes.len() as u64) as usize;
        let end = (offset.saturating_add(len)).min(d.bytes.len() as u64) as usize;
        Ok(d.bytes[start..end].to_vec())
    }
    fn name(&mut self, doc: Resource<DocHandle>) -> String {
        self.table.get(&doc).map(|d| d.name.clone()).unwrap_or_default()
    }
    fn cancelled(&mut self, _: Resource<DocHandle>) -> bool {
        false
    }
    fn drop(&mut self, doc: Resource<DocHandle>) -> wasmtime::Result<()> {
        self.table.delete(doc)?;
        Ok(())
    }
}

/// How a call ended, when it didn't return.
#[derive(Debug)]
enum Ended {
    Deadline,
    Memory(String),
    Trap(String),
    Other(String),
}

impl Ended {
    fn kind(&self) -> &'static str {
        match self {
            Ended::Deadline => "deadline",
            Ended::Memory(_) => "memory-limit",
            Ended::Trap(_) => "trap",
            Ended::Other(_) => "wasmtime-error",
        }
    }
}

struct Host {
    engine: Engine,
    pre: ViewerPre<Data>,
    rt: tokio::runtime::Runtime,
}

/// The calls waiting on a host import, woken on the next tick (engine.rs's `WAITING`).
static WAITING: Mutex<Vec<Waker>> = Mutex::new(Vec::new());

/// engine.rs's `wake_on_tick`.
fn wake_on_tick(waker: &Waker) {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    if !waiting.iter().any(|w| w.will_wake(waker)) {
        waiting.push(waker.clone());
    }
}

/// kiln-plugin's engine: the component model and epoch interruption, nothing else changed,
/// with a ticker advancing the epoch and waking the waiting calls every 2 ms (engine.rs's
/// `tick`, which also sleeps while no call runs).
fn engine() -> Engine {
    let mut config = Config::new();
    config.wasm_component_model(true).epoch_interruption(true);
    let engine = Engine::new(&config).unwrap();
    let ticking = engine.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(EPOCH);
            ticking.increment_epoch();
            let waiting = mem::take(&mut *WAITING.lock().unwrap_or_else(PoisonError::into_inner));
            waiting.into_iter().for_each(Waker::wake);
        }
    });
    engine
}

impl Host {
    fn new(engine: Engine, component: &Component) -> Self {
        let mut linker = Linker::<Data>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).unwrap();
        Viewer::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |d| d).unwrap();
        let pre = ViewerPre::new(linker.instantiate_pre(component).unwrap()).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        Self { engine, pre, rt }
    }

    /// A cold session: a fresh store (no preopens, env or args), instantiated.
    fn session(&self) -> Result<(Session, Duration), Ended> {
        let data = Data {
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limiter: Limiter::new(),
            deadline: None,
            timed_out: false,
        };
        let mut store = Store::new(&self.engine, data);
        store.limiter(|d| &mut d.limiter);
        // runner.rs's callback, without the program-runs extension: absolute from dispatch.
        store.epoch_deadline_callback(|mut store| {
            let data = store.data_mut();
            if data.deadline.is_some_and(|d| Instant::now() >= d) {
                data.timed_out = true;
                return Ok(UpdateDeadline::Interrupt);
            }
            Ok(UpdateDeadline::Continue(1))
        });
        let start = Instant::now();
        let pre = &self.pre;
        let viewer = guarded(&self.rt, &mut store, OPEN_DEADLINE, async |s| pre.instantiate_async(s).await)?;
        Ok((Session { store, viewer }, start.elapsed()))
    }
}

struct Session {
    store: Store<Data>,
    viewer: Viewer,
}

/// Runs `call` with an absolute deadline: runner.rs's `guarded`, with §3's session deadline.
/// The epoch stops guest code at the deadline; a call still pending then (waiting on a host
/// import) is dropped; and a call that returns past its deadline has overrun too.
fn guarded<R>(
    rt: &tokio::runtime::Runtime,
    store: &mut Store<Data>,
    deadline: Duration,
    call: impl AsyncFnOnce(&mut Store<Data>) -> wasmtime::Result<R>,
) -> Result<R, Ended> {
    let ends = Instant::now() + deadline;
    let passed = || Instant::now() >= ends;
    let data = store.data_mut();
    data.deadline = Some(ends);
    data.timed_out = false;
    data.limiter.refused = false;
    store.set_epoch_deadline(1);
    let returned = rt.block_on(async {
        let mut call = pin!(call(&mut *store));
        poll_fn(|cx| {
            if let Poll::Ready(returned) = call.as_mut().poll(cx) {
                return Poll::Ready(Some(returned));
            }
            if passed() {
                return Poll::Ready(None);
            }
            wake_on_tick(cx.waker());
            Poll::Pending
        })
        .await
    });
    let overran = passed();
    let data = store.data_mut();
    data.deadline = None;
    let timed_out = data.timed_out || overran;
    let returned = match returned {
        Some(returned) if !timed_out => returned,
        _ => return Err(Ended::Deadline),
    };
    match returned {
        Ok(r) => Ok(r),
        Err(e) if data.limiter.refused => Err(Ended::Memory(format!("{e:#}"))),
        Err(e) => match e.downcast_ref::<Trap>() {
            Some(trap) => {
                // SPIKE_TRAPS=1 prints the whole trap with its wasm backtrace.
                if env::var_os("SPIKE_TRAPS").is_some() {
                    eprintln!("{e:?}");
                }
                Err(Ended::Trap(format!("{trap}: {}", first_line(&format!("{e:?}")))))
            }
            None => Err(Ended::Other(first_line(&format!("{e:#}")))),
        },
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(160).collect()
}

/// The page's 512-pixel tile grid at `scale`, edge tiles cut to the page.
fn grid(w: f32, h: f32, scale: f32) -> Vec<core::R> {
    let (pw, ph) = ((w * scale).ceil(), (h * scale).ceil());
    let mut tiles = Vec::new();
    let mut y = 0.0;
    while y < ph {
        let mut x = 0.0;
        while x < pw {
            tiles.push(core::R { x, y, w: TILE.min(pw - x), h: TILE.min(ph - y) });
            x += TILE;
        }
        y += TILE;
    }
    tiles
}

fn whole(w: f32, h: f32, scale: f32) -> Vec<core::R> {
    vec![core::R { x: 0.0, y: 0.0, w: (w * scale).ceil(), h: (h * scale).ceil() }]
}

fn rects(tiles: &[core::R]) -> Vec<Rect> {
    tiles.iter().map(|t| Rect { x: t.x, y: t.y, width: t.w, height: t.h }).collect()
}

/// A call's result in one word, for tallies.
type Outcome = Result<String, String>;

impl Session {
    fn open(&mut self, host: &Host, bytes: &Arc<Vec<u8>>, name: &str) -> Result<Result<Vec<(f32, f32)>, OpenError>, Ended> {
        let doc = self
            .store
            .data_mut()
            .table
            .push(DocHandle { bytes: bytes.clone(), name: name.into() })
            .unwrap();
        let v = &self.viewer;
        let info = guarded(&host.rt, &mut self.store, OPEN_DEADLINE, async |s| {
            v.fastedit_editor_viewer_session().call_open(s, doc, None).await
        })?;
        Ok(info.map(|i| i.pages.iter().map(|p| (p.width, p.height)).collect()))
    }

    fn render(&mut self, host: &Host, page: u32, scale: f32, tiles: &[core::R]) -> Result<Result<usize, GuestError>, Ended> {
        let v = &self.viewer;
        let tiles = rects(tiles);
        let r = guarded(&host.rt, &mut self.store, CALL_DEADLINE, async |s| {
            v.fastedit_editor_viewer_session().call_render(s, page, scale, &tiles).await
        })?;
        Ok(r.map(|tiles| tiles.iter().map(|t| t.rgba.len()).sum()))
    }

    fn layout(&mut self, host: &Host, page: u32) -> Result<Result<(String, usize), GuestError>, Ended> {
        let v = &self.viewer;
        let r = guarded(&host.rt, &mut self.store, CALL_DEADLINE, async |s| {
            v.fastedit_editor_viewer_session().call_layout(s, page).await
        })?;
        Ok(r.map(|l| {
            let n = l.boxes.len();
            (l.text, n)
        }))
    }

    fn peak(&self) -> usize {
        self.store.data().limiter.peak
    }
}

fn describe<T: std::fmt::Debug, E: std::fmt::Debug>(r: &Result<Result<T, E>, Ended>) -> Outcome {
    match r {
        Ok(Ok(_)) => Ok("ok".into()),
        Ok(Err(e)) => Err(format!("error: {}", first_line(&format!("{e:?}")))),
        Err(e) => Err(format!("{}: {}", e.kind(), match e {
            Ended::Deadline => String::new(),
            Ended::Memory(m) | Ended::Trap(m) | Ended::Other(m) => first_line(m),
        })),
    }
}

fn stats(mut v: Vec<Duration>) -> (f64, f64) {
    v.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let n = v.len();
    let median = if n % 2 == 1 { ms(v[n / 2]) } else { (ms(v[n / 2 - 1]) + ms(v[n / 2])) / 2.0 };
    (median, ms(v[0]))
}

fn mib(b: usize) -> f64 {
    b as f64 / (1 << 20) as f64
}

fn load(wasm: &str) -> (Engine, Component, Duration) {
    let engine = engine();
    let bytes = fs::read(wasm).unwrap();
    let start = Instant::now();
    let component = Component::new(&engine, &bytes).unwrap();
    (engine, component, start.elapsed())
}

fn read_fixture(path: &str) -> (Arc<Vec<u8>>, String) {
    let bytes = Arc::new(fs::read(path).unwrap());
    let name = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
    (bytes, name)
}

/// `compile <wasm> <cache file> <runs>`: cold compiles, then cached loads (read the file,
/// deserialize, as kiln-plugin's ComponentCache does), and one instantiation.
fn compile(args: &[String]) {
    let (wasm, cache, runs) = (&args[0], &args[1], args[2].parse::<usize>().unwrap());
    let engine = engine();
    let bytes = fs::read(wasm).unwrap();
    let mut cold = Vec::new();
    let mut component = None;
    for _ in 0..runs {
        let start = Instant::now();
        component = Some(Component::new(&engine, &bytes).unwrap());
        cold.push(start.elapsed());
    }
    let component = component.unwrap();
    let serialized = component.serialize().unwrap();
    fs::write(cache, &serialized).unwrap();
    let mut cached = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let read = fs::read(cache).unwrap();
        // SAFETY: we just wrote it with this engine.
        let c = unsafe { Component::deserialize(&engine, &read) }.unwrap();
        cached.push(start.elapsed());
        drop(c);
    }
    let host = Host::new(engine, &component);
    let mut inst = Vec::new();
    for _ in 0..runs {
        inst.push(host.session().map_err(|e| e.kind()).unwrap().1);
    }
    let (cm, cmin) = stats(cold);
    let (hm, hmin) = stats(cached);
    let (im, imin) = stats(inst);
    println!("wasm {} bytes, compiled entry {} bytes", bytes.len(), serialized.len());
    println!("cold compile    median {cm:.0} ms  min {cmin:.0} ms  ({runs} runs)");
    println!("cached load     median {hm:.1} ms  min {hmin:.1} ms");
    println!("instantiate     median {im:.2} ms  min {imin:.2} ms");
}

/// This thread's CPU time: the guest runs on the calling thread, so this is a render's own work,
/// whatever other processes take of the machine.
fn cpu_now() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid out-pointer for clock_gettime.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// Times `f` in wall-clock and thread CPU time.
fn timed<R>(samples: &mut Vec<(Duration, Duration)>, f: impl FnOnce() -> R) -> R {
    let (wall, cpu) = (Instant::now(), cpu_now());
    let r = f();
    samples.push((wall.elapsed(), cpu_now() - cpu));
    r
}

/// "wall median/min, cpu median/min" in ms.
fn both(v: &[(Duration, Duration)]) -> (String, f64) {
    let (wm, wmin) = stats(v.iter().map(|s| s.0).collect());
    let (cm, cmin) = stats(v.iter().map(|s| s.1).collect());
    (format!("{wm:>7.1}/{wmin:>7.1} cpu {cm:>7.1}/{cmin:>7.1}"), cm)
}

/// `bench <wasm> <fixture> <page> <runs>`: per scale (1, 2) and shape (whole page, tile grid),
/// `runs` cold renders (each in a fresh session after its `open`) and `runs` warm repeats in one
/// session, in wasm and natively, each in wall-clock and thread CPU time (median/min, ms); plus
/// instantiate and open times.
fn bench(args: &[String]) {
    let (wasm, fixture, page, runs) = (&args[0], &args[1], args[2].parse::<u32>().unwrap(), args[3].parse::<usize>().unwrap());
    let (engine, component, _) = load(wasm);
    let host = Host::new(engine, &component);
    let (bytes, name) = read_fixture(fixture);
    let mut inst = Vec::new();
    let mut opens = Vec::new();
    let mut native_opens = Vec::new();
    println!("{name} page {page} ({} bytes); each cell wall median/min, cpu median/min, ms", bytes.len());
    println!("case          tiles | wasm cold                      | wasm warm                      | native cold                    | native warm                    | cpu ratio | peak MiB");
    for scale in [1.0f32, 2.0] {
        for shape in ["whole", "grid"] {
            let (mut cold, mut warm, mut ncold, mut nwarm) = (vec![], vec![], vec![], vec![]);
            let mut ntiles = 0;
            let mut peak = 0;
            // Renders that didn't return a tile set (a deadline, say), counted and shown.
            let mut lost: Vec<String> = Vec::new();
            for run in 0..runs {
                let (mut s, t) = host.session().unwrap();
                inst.push(t);
                let start = Instant::now();
                let sizes = s.open(&host, &bytes, &name).unwrap().ok().unwrap();
                opens.push(start.elapsed());
                let (w, h) = sizes[page as usize];
                let tiles = if shape == "whole" { whole(w, h, scale) } else { grid(w, h, scale) };
                ntiles = tiles.len();
                let mut sample = Vec::new();
                let r = timed(&mut sample, || s.render(&host, page, scale, &tiles));
                if let Err(e) = describe(&r) {
                    lost.push(e);
                    continue;
                }
                cold.extend(sample);
                if run == runs - 1 {
                    for _ in 0..runs {
                        let mut sample = Vec::new();
                        let r = timed(&mut sample, || s.render(&host, page, scale, &tiles));
                        if let Err(e) = describe(&r) {
                            lost.push(format!("warm: {e}"));
                            break;
                        }
                        warm.extend(sample);
                    }
                }
                peak = peak.max(s.peak());
                // Natively, the same steps.
                let start = Instant::now();
                let doc = core::open(bytes.to_vec(), None).ok().unwrap();
                native_opens.push(start.elapsed());
                timed(&mut ncold, || std::hint::black_box(doc.render(page, scale, &tiles).unwrap()));
                if run == runs - 1 {
                    for _ in 0..runs {
                        timed(&mut nwarm, || std::hint::black_box(doc.render(page, scale, &tiles).unwrap()));
                    }
                }
            }
            let case = format!("scale {scale} {shape:<5} {ntiles:>5}");
            if !lost.is_empty() {
                println!("{case} | {} of {runs} cold renders lost: {}", lost.len(), lost[0]);
            }
            if cold.is_empty() || warm.is_empty() {
                continue;
            }
            let (c, ccpu) = both(&cold);
            let (w, _) = both(&warm);
            let (nc, nccpu) = both(&ncold);
            let (nw, _) = both(&nwarm);
            println!("{case} | {c} | {w} | {nc} | {nw} | {:>8.2}x | {:.1}", ccpu / nccpu, mib(peak));
        }
    }
    let (im, imin) = stats(inst);
    let (om, omin) = stats(opens);
    let (nom, nomin) = stats(native_opens);
    println!("instantiate median {im:.2} ms min {imin:.2} ms; open median {om:.2} ms min {omin:.2} ms; native open median {nom:.2} ms min {nomin:.2} ms");
}

/// `reparse <wasm> <fixture> <page> <runs>`: what a one-shot job pays per request: a cold
/// instance, `open`, then the page's scale-2 tile grid.
fn reparse(args: &[String]) {
    let (wasm, fixture, page, runs) = (&args[0], &args[1], args[2].parse::<u32>().unwrap(), args[3].parse::<usize>().unwrap());
    let (engine, component, _) = load(wasm);
    let host = Host::new(engine, &component);
    let (bytes, name) = read_fixture(fixture);
    let (mut inst, mut open, mut first, mut total, mut again) = (vec![], vec![], vec![], vec![], vec![]);
    for _ in 0..runs {
        let all = Instant::now();
        let (mut s, t) = host.session().unwrap();
        inst.push(t);
        let start = Instant::now();
        let sizes = s.open(&host, &bytes, &name).unwrap().ok().unwrap();
        open.push(start.elapsed());
        let (w, h) = sizes[page as usize];
        let tiles = grid(w, h, 2.0);
        let start = Instant::now();
        s.render(&host, page, 2.0, &tiles).unwrap().unwrap();
        first.push(start.elapsed());
        total.push(all.elapsed());
        let start = Instant::now();
        s.render(&host, page, 2.0, &tiles).unwrap().unwrap();
        again.push(start.elapsed());
    }
    let p = |n: &str, v: Vec<Duration>| {
        let (m, min) = stats(v);
        println!("{n:<34} median {m:>8.2} ms  min {min:>8.2} ms");
    };
    println!("{name} page {page}, scale 2 tile grid, {runs} cold instances");
    p("instantiate", inst);
    p("open", open);
    p("first render (cold caches)", first);
    p("one-shot total (inst+open+render)", total);
    p("same render again in the session", again);
}

/// `memory <wasm> <fixture> [pages]`: one session; every page (or the first `pages`) rendered
/// at scale 1 whole, at scale 2 as its grid, and laid out; peak store memory as it goes.
fn memory(args: &[String]) {
    let (engine, component, _) = load(&args[0]);
    let host = Host::new(engine, &component);
    let (bytes, name) = read_fixture(&args[1]);
    let (mut s, _) = host.session().unwrap();
    let after_inst = s.peak();
    let sizes = match s.open(&host, &bytes, &name) {
        Ok(Ok(sizes)) => sizes,
        other => {
            println!("{name}: open {:?}", describe(&other));
            return;
        }
    };
    let after_open = s.peak();
    let pages = args.get(2).map_or(sizes.len(), |p| p.parse::<usize>().unwrap().min(sizes.len()));
    let start = Instant::now();
    let mut failures = 0;
    let checkpoint = (pages / 10).max(1);
    for (i, &(w, h)) in sizes.iter().enumerate().take(pages) {
        for r in [
            describe(&s.render(&host, i as u32, 1.0, &whole(w, h, 1.0))),
            describe(&s.render(&host, i as u32, 2.0, &grid(w, h, 2.0))),
            describe(&s.layout(&host, i as u32)),
        ] {
            if let Err(e) = r {
                failures += 1;
                if failures < 5 {
                    println!("  page {i}: {e}");
                }
                if e.starts_with("trap") || e.starts_with("memory") || e.starts_with("deadline") {
                    println!("  session lost at page {i}; peak {:.1} MiB", mib(s.peak()));
                    return;
                }
            }
        }
        if (i + 1) % checkpoint == 0 || i + 1 == pages {
            println!("  after page {:>4}: peak {:>6.1} MiB  ({:.1} s)", i + 1, mib(s.peak()), start.elapsed().as_secs_f64());
        }
    }
    println!(
        "{name}: {} pages, {pages} rendered; peak after instantiate {:.1} MiB, after open {:.1} MiB, at the end {:.1} MiB; {failures} failed calls",
        sizes.len(),
        mib(after_inst),
        mib(after_open),
        mib(s.peak())
    );
}

/// `text <wasm> <fixture> <page>`: `layout` through the component, and a sample of its boxes.
fn text(args: &[String]) {
    let (engine, component, _) = load(&args[0]);
    let host = Host::new(engine, &component);
    let (bytes, name) = read_fixture(&args[1]);
    let page = args[2].parse::<u32>().unwrap();
    let (mut s, _) = host.session().unwrap();
    s.open(&host, &bytes, &name).unwrap().ok().unwrap();
    let start = Instant::now();
    let (text, boxes) = s.layout(&host, page).unwrap().unwrap();
    let took = start.elapsed();
    let native = core::open(bytes.to_vec(), None).ok().unwrap();
    let (_, nboxes) = native.layout(page).unwrap();
    println!("{name} page {page}: {} chars, {boxes} boxes, layout {:.1} ms in wasm", text.chars().count(), took.as_secs_f64() * 1000.0);
    println!("first 400 chars: {:?}", text.chars().take(400).collect::<String>());
    for (i, (c, b)) in text.chars().zip(nboxes.iter()).enumerate().filter(|(_, (c, _))| !c.is_whitespace()).take(6) {
        println!("  char {i} {c:?}: x {:.1} y {:.1} w {:.1} h {:.1} pt", b.x, b.y, b.w, b.h);
    }
}

/// `hostile <wasm> <fixture>`: open, render page 0 at scale 1 whole and at scale 2 as its
/// grid, and lay it out, each in the same session until one ends it; how each ended.
fn hostile(args: &[String]) {
    let (engine, component, _) = load(&args[0]);
    let host = Host::new(engine, &component);
    let (bytes, name) = read_fixture(&args[1]);
    let (mut s, _) = host.session().unwrap();
    let report = |step: &str, r: Outcome, took: Duration, peak: usize| {
        println!("  {step:<22} {:<60} {:>8.0} ms  peak {:>6.1} MiB", match r { Ok(o) => o, Err(e) => e }, took.as_secs_f64() * 1000.0, mib(peak));
    };
    println!("{name} ({} bytes)", bytes.len());
    let start = Instant::now();
    let opened = s.open(&host, &bytes, &name);
    report("open", describe(&opened), start.elapsed(), s.peak());
    let Ok(Ok(sizes)) = opened else { return };
    println!("  {} page(s)", sizes.len());
    let Some(&(w, h)) = sizes.first() else { return };
    for (step, scale, tiles) in [("render scale 1 whole", 1.0, whole(w, h, 1.0)), ("render scale 2 grid", 2.0, grid(w, h, 2.0))] {
        let start = Instant::now();
        let r = s.render(&host, 0, scale, &tiles);
        let ended = r.is_err();
        report(step, describe(&r), start.elapsed(), s.peak());
        if ended {
            return;
        }
    }
    let start = Instant::now();
    let r = s.layout(&host, 0);
    report("layout", describe(&r), start.elapsed(), s.peak());
}

/// xorshift64*: the mutation run's seeded generator.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + rng.below(8) {
        if v.is_empty() {
            break;
        }
        let at = rng.below(v.len());
        match rng.below(6) {
            0 => v[at] ^= 1 << rng.below(8),
            1 => v[at] = rng.next() as u8,
            2 => {
                let n = 1 + rng.below(64.min(v.len() - at));
                v.drain(at..at + n);
            }
            3 => {
                let from = rng.below(v.len());
                let n = 1 + rng.below(64.min(v.len() - from));
                let chunk = v[from..from + n].to_vec();
                v.splice(at..at, chunk);
            }
            4 => {
                // An interesting number where a digit was.
                let n = [b"0".as_slice(), b"-1", b"4294967295", b"99999999999", b"65536", b"1e308"][rng.below(6)];
                v.splice(at..(at + 1).min(v.len()), n.iter().copied());
            }
            _ => v.truncate(at.max(1)),
        }
    }
    v
}

/// `fuzz <wasm> <seconds> <seed> <fixture>...`: mutates a fixture, then open, render page 0 at
/// scale 1 and lay it out in a fresh session; tallies how each call ended. A host panic is
/// caught and counted as a host failure; an abort would end the run (it didn't).
fn fuzz(args: &[String]) {
    let (engine, component, _) = load(&args[0]);
    let host = Host::new(engine, &component);
    let secs = args[1].parse::<u64>().unwrap();
    let mut rng = Rng(args[2].parse::<u64>().unwrap() | 1);
    let fixtures: Vec<Vec<u8>> = args[3..].iter().map(|p| fs::read(p).unwrap()).collect();
    let mut tally: std::collections::BTreeMap<String, usize> = Default::default();
    let (mut iterations, mut host_failures, mut slowest) = (0usize, 0usize, Duration::ZERO);
    let mut peak = 0;
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        iterations += 1;
        let src = &fixtures[rng.below(fixtures.len())];
        let bytes = Arc::new(mutate(&mut rng, src));
        let start = Instant::now();
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let mut outcomes = Vec::new();
            let (mut s, _) = match host.session() {
                Ok(s) => s,
                Err(e) => return (vec![format!("instantiate {}", e.kind())], 0),
            };
            let opened = s.open(&host, &bytes, "fuzz.pdf");
            outcomes.push(format!("open {}", kind(&describe(&opened))));
            if let Ok(Ok(sizes)) = opened
                && let Some(&(w, h)) = sizes.first()
            {
                let r = s.render(&host, 0, 1.0, &whole(w.clamp(1.0, 2000.0), h.clamp(1.0, 2000.0), 1.0));
                let ended = r.is_err();
                outcomes.push(format!("render {}", kind(&describe(&r))));
                if !ended {
                    outcomes.push(format!("layout {}", kind(&describe(&s.layout(&host, 0)))));
                }
            }
            (outcomes, s.peak())
        }));
        slowest = slowest.max(start.elapsed());
        match ran {
            Ok((outcomes, p)) => {
                peak = peak.max(p);
                for o in outcomes {
                    *tally.entry(o).or_default() += 1;
                }
            }
            Err(_) => host_failures += 1,
        }
    }
    println!("{iterations} iterations in {secs} s, seed {}, host failures {host_failures}, slowest iteration {:.0} ms, peak store {:.1} MiB", args[2], slowest.as_secs_f64() * 1000.0, mib(peak));
    for (k, n) in tally {
        println!("  {k:<34} {n}");
    }
}

/// `native <fixture>`: open and render page 0 at scale 1 natively, to read the panic message a
/// trap in the guest stands for (the guest is built with `panic = "abort"`).
fn native(args: &[String]) {
    let (bytes, name) = read_fixture(&args[0]);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let doc = core::open(bytes.to_vec(), None).ok().expect("open");
        let sizes = doc.page_sizes();
        let rendered = sizes.first().map(|&(w, h)| doc.render(0, 1.0, &whole(w, h, 1.0)).map(|t| t.len()));
        (sizes.len(), rendered)
    }));
    println!("{name} natively: {}", match ran {
        Ok(r) => format!("{r:?}"),
        Err(p) => format!("panicked: {}", p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()),
    });
}

fn kind(o: &Outcome) -> String {
    match o {
        Ok(_) => "ok".into(),
        Err(e) => e.split(':').next().unwrap_or("").to_string(),
    }
}

fn usage() -> ! {
    eprintln!("usage: pdf-spike-host compile|bench|reparse|memory|text|hostile|fuzz|native <args>");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };
    let rest = &args[1..];
    match cmd.as_str() {
        "compile" => compile(rest),
        "bench" => bench(rest),
        "reparse" => reparse(rest),
        "memory" => memory(rest),
        "text" => text(rest),
        "hostile" => hostile(rest),
        "fuzz" => fuzz(rest),
        "native" => native(rest),
        _ => usage(),
    }
}
```

### `build.zsh`

```zsh
#!/usr/bin/env zsh
# Builds the components the speed, memory and hostile runs use, into out/:
#   measured.wasm     the plugin as it would ship: opt-level s, embed-fonts and embed-cmaps
#   s-simd128.wasm    the same with wasm SIMD (-C target-feature=+simd128)
#   s-safe-bench.wasm the same over a copy of hayro-interpret 0.10.0 without hayro-syntax's
#                     `unsafe` feature, which hayro-interpret turns on unconditionally
#   debug/            the measured build unstripped, for trap backtraces (SPIKE_TRAPS=1)
set -eu
here=${0:A:h}
out=$here/out
mkdir -p $out/debug
cd $here/guest
feats=(--release --target wasm32-wasip2 --features embed-fonts,embed-cmaps)
# Everything the lock names, so hayro-interpret's source is in the registry before it is copied.
cargo fetch --locked
# The copy of hayro-interpret, with "unsafe" dropped from its hayro-syntax features.
if [[ ! -d $here/vendor/hayro-interpret-0.10.0 ]]; then
  mkdir -p $here/vendor
  cp -r ${CARGO_HOME:-$HOME/.cargo}/registry/src/index.crates.io-*/hayro-interpret-0.10.0 $here/vendor/
  rm -f $here/vendor/hayro-interpret-0.10.0/{.cargo-ok,.cargo_vcs_info.json}
  python3 -I - $here/vendor/hayro-interpret-0.10.0/Cargo.toml <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
old = 'features = [\n    "std",\n    "images",\n    "unsafe",\n]'
assert old in s
open(p, "w").write(s.replace(old, 'features = [\n    "std",\n    "images",\n]'))
PY
fi
CARGO_TARGET_DIR=$here/target-guest CARGO_BUILD_BUILD_DIR=$here/target-guest/build cargo build --locked $feats
cp $here/target-guest/wasm32-wasip2/release/pdf_spike_guest.wasm $out/measured.wasm
CARGO_TARGET_DIR=$here/target-guest-simd CARGO_BUILD_BUILD_DIR=$here/target-guest-simd/build \
  RUSTFLAGS="-C target-feature=+simd128" cargo build --locked $feats
cp $here/target-guest-simd/wasm32-wasip2/release/pdf_spike_guest.wasm $out/s-simd128.wasm
# The patch rewrites the lock file (so no --locked here): restored afterwards.
cp Cargo.lock $out/Cargo.lock.saved
patch=(--config "patch.crates-io.hayro-interpret.path=\"$here/vendor/hayro-interpret-0.10.0\"")
CARGO_TARGET_DIR=$here/target-guest-safe CARGO_BUILD_BUILD_DIR=$here/target-guest-safe/build \
  cargo build $feats $patch
cargo tree --target wasm32-wasip2 --features embed-fonts,embed-cmaps -e normal $patch | grep -c zlib-rs || true
cp $here/target-guest-safe/wasm32-wasip2/release/pdf_spike_guest.wasm $out/s-safe-bench.wasm
cp $out/Cargo.lock.saved Cargo.lock
CARGO_TARGET_DIR=$here/target-guest-debug CARGO_BUILD_BUILD_DIR=$here/target-guest-debug/build \
  cargo build --locked $feats --config 'profile.release.strip=false' --config 'profile.release.debug="line-tables-only"'
cp $here/target-guest-debug/wasm32-wasip2/release/pdf_spike_guest.wasm $out/debug/measured.wasm
for w in measured s-simd128 s-safe-bench; do
  gzip -9 -k -f $out/$w.wasm
  printf "%-14s %9d bytes, gzip -9 %9d\n" $w $(stat -c %s $out/$w.wasm $out/$w.wasm.gz)
done
```

### `sizes.zsh`

```zsh
#!/usr/bin/env zsh
# The size matrix: opt-level s and z, with and without embed-fonts (embed-cmaps on in both, as
# hayro's defaults; and both off), before and after wasm-opt -Oz, each from a fresh target and
# build dir. wasm-opt works on core modules, so the component is linked without its wrapping
# (wasm-component-ld's --skip-wit-component), optimised, then wrapped by wasm-tools.
set -eu
here=${0:A:h}
opt=$here/tools/binaryen/binaryen-version_134.a/bin/wasm-opt
tools=$here/tools/wasm-tools/bin/wasm-tools
out=$here/out
mkdir -p $out
cd $here/guest
for level in s z; do
  for feats in "embed-fonts,embed-cmaps" "embed-cmaps" ""; do
    tag=$level-${feats:-none}
    tag=${tag//,/+}
    dir=$(mktemp -d)
    export CARGO_TARGET_DIR=$dir CARGO_BUILD_BUILD_DIR=$dir/build
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=$level
    args=(--locked --release --target wasm32-wasip2 --no-default-features)
    [[ -n $feats ]] && args+=(--features $feats)
    cargo build $args 2>/dev/null
    cp $dir/wasm32-wasip2/release/pdf_spike_guest.wasm $out/$tag.wasm
    # The core module alone, then wasm-opt, then wrapped again.
    RUSTFLAGS="-C link-arg=--skip-wit-component" cargo build $args 2>/dev/null
    cp $dir/wasm32-wasip2/release/pdf_spike_guest.wasm $out/$tag.core.wasm
    $opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
      --enable-mutable-globals --enable-reference-types --enable-multivalue \
      $out/$tag.core.wasm -o $out/$tag.core.opt.wasm
    $tools component new $out/$tag.core.opt.wasm -o $out/$tag.opt.wasm
    $tools validate $out/$tag.opt.wasm
    rm -rf $dir
    gzip -9 -k -f $out/$tag.wasm
    gzip -9 -k -f $out/$tag.opt.wasm
    printf "%-28s component %9d  core %9d  core+wasm-opt %9d  component+wasm-opt %9d  gz %9d  opt.gz %9d\n" \
      $tag $(stat -c %s $out/$tag.wasm $out/$tag.core.wasm $out/$tag.core.opt.wasm $out/$tag.opt.wasm \
        $out/$tag.wasm.gz $out/$tag.opt.wasm.gz)
  done
done
```

### `package.zsh`

```zsh
#!/usr/bin/env zsh
# The installed size and the archive sizes of a plugin directory as V9 would ship it:
# extension.toml, the component, LICENSE (the first-party plugins' Apache-2.0 text) and a short
# README. The manifest follows extensions/plugins/todos/extension.toml with §2's viewer claim;
# its exact keys are V1's, so it stands in for size only. Usage: package.zsh <repo> [component]
set -eu
here=${0:A:h}
repo=${1:A}
wasm=${2:-$here/out/measured.wasm}
dir=$(mktemp -d)/tenmoku.pdf
mkdir -p $dir
cp $wasm $dir/pdf.wasm
cp $repo/extensions/plugins/todos/LICENSE $dir/LICENSE
cat > $dir/extension.toml <<'TOML'
id = "tenmoku.pdf"
name = "PDF Viewer"
version = "0.1.0"
license = "Apache-2.0"
description = "Shows PDF files: pages, zoom, text selection and Find, rendered by hayro in the plugin sandbox."

[engine]
tenmoku = "1.1"

[contributes.plugin]
wasm = "pdf.wasm"
capabilities = ["viewers", "clipboard"]

[[contributes.plugin.viewers]]
id = "pdf"
title = "PDF Viewer"
extensions = ["pdf"]
magic = "%PDF-"
TOML
cat > $dir/README.md <<'MD'
# PDF Viewer

Shows PDF files in Tenmoku. Pages are rendered by [hayro](https://github.com/LaurenzV/hayro)
(Apache-2.0 OR MIT) inside the plugin sandbox; the plugin reads only the file you open.
MD
cd ${dir:h}
print "files:"; ls -l tenmoku.pdf | tail -n +2
print "installed: $(du -sb tenmoku.pdf | cut -f1) bytes apparent, $(du -s --block-size=1 tenmoku.pdf | cut -f1) bytes on disk"
tar -cf - tenmoku.pdf | gzip -9 -n > tenmoku.pdf.tar.gz
python3 -I -c "
import os, zipfile
with zipfile.ZipFile('tenmoku.pdf.zip', 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for root, _, files in os.walk('tenmoku.pdf'):
        for f in sorted(files):
            z.write(os.path.join(root, f))
"
print "tenmoku.pdf.tar.gz (gzip -9): $(stat -c %s tenmoku.pdf.tar.gz) bytes"
print "tenmoku.pdf.zip (deflate 9): $(stat -c %s tenmoku.pdf.zip) bytes"
rm -rf ${dir:h}
```

### `run.zsh`

```zsh
#!/usr/bin/env zsh
# Every measurement but sizes.zsh, in order, with the load average before each.
# Usage: run.zsh <guest component> [runs]   (outputs to stdout; tee it)
set -u
here=${0:A:h}
H=$here/target-host/release/pdf-spike-host
W=${1:A}
N=${2:-20}
F=$here/fixtures
step() { print "\n### $* ($(date -u +%H:%M:%S)Z, load $(cut -d' ' -f1-3 /proc/loadavg))" }
step compile;  $H compile $W $here/out/entry.cwasm 5
for fx in "attention-1706.03762v7.pdf 1" "perf_images_jpeg_large.pdf 0" "perf_codecs_jbig2.pdf 0"; do
  set -- ${=fx}
  step bench $1;   $H bench $W $F/$1 $2 $N
  step reparse $1; $H reparse $W $F/$1 $2 $N
done
step reparse long-500; $H reparse $W $F/long-500.pdf 0 $N
for fx in attention-1706.03762v7.pdf perf_images_jpeg_large.pdf perf_codecs_jbig2.pdf tracemonkey.pdf long-500.pdf; do
  step memory $fx; $H memory $W $F/$fx
done
step text; $H text $W $F/attention-1706.03762v7.pdf 1; $H text $W $F/perf_codecs_jbig2.pdf 0; $H text $W $F/tracemonkey.pdf 0
for fx in $F/hostile-*.pdf; do
  step hostile ${fx:t}; $H hostile $W $fx; print "  exit status $?"
done
step fuzz; $H fuzz $W 60 2577 $F/attention-1706.03762v7.pdf $F/perf_images_jpeg_large.pdf $F/perf_codecs_jbig2.pdf $F/tracemonkey.pdf $F/perf_images_scan_bilevel.pdf; print "  exit status $?"
```

### `speed.zsh`

```zsh
#!/usr/bin/env zsh
# The speed table: the three components interleaved per fixture, so they see the same load.
# Usage: speed.zsh [runs]
set -u
here=${0:A:h}
H=$here/target-host/release/pdf-spike-host
F=$here/fixtures
N=${1:-20}
step() { print "\n### $* ($(date -u +%H:%M:%S)Z, load $(cut -d' ' -f1-3 /proc/loadavg))" }
for fx in "attention-1706.03762v7.pdf 1 $N" "perf_images_jpeg_large.pdf 0 $N" "perf_codecs_jbig2.pdf 0 $N" "attention-1706.03762v7.pdf 13 5"; do
  set -- ${=fx}
  for w in measured s-simd128 s-safe-bench; do
    step bench $w $1 page $2; $H bench $here/out/$w.wasm $F/$1 $2 $3
  done
done
```

### `variants.zsh`

```zsh
#!/usr/bin/env zsh
# The speed of the two variant components beside the measured one, and the two heaviest pages
# of the text fixture. Usage: variants.zsh [runs]
set -u
here=${0:A:h}
H=$here/target-host/release/pdf-spike-host
F=$here/fixtures
N=${1:-20}
step() { print "\n### $* ($(date -u +%H:%M:%S)Z, load $(cut -d' ' -f1-3 /proc/loadavg))" }
for w in s-simd128 s-safe-bench; do
  for fx in "attention-1706.03762v7.pdf 1" "perf_images_jpeg_large.pdf 0" "perf_codecs_jbig2.pdf 0"; do
    set -- ${=fx}
    step bench $w $1; $H bench $here/out/$w.wasm $F/$1 $2 $N
  done
done
for p in 12 13 14; do
  step bench measured attention page $p; $H bench $here/out/measured.wasm $F/attention-1706.03762v7.pdf $p 5
done
```

### `hostile.zsh`

```zsh
#!/usr/bin/env zsh
# The hostile-input record: every crafted file and the control in the measured component, then
# natively, the huge JPEG's trap with its backtrace, and the two seeded mutation runs.
set -u
here=${0:A:h}
P=$here/target-host/release/pdf-spike-host
W=$here/out/measured.wasm
F=$here/fixtures
step() { print "\n### $* ($(date -u +%H:%M:%S)Z, load $(cut -d' ' -f1-3 /proc/loadavg))" }
for f in $F/hostile-*.pdf $F/control-*.pdf; do
  step hostile ${f:t}; $P hostile $W $f; print "  exit status $?"
done
step natively
for f in $F/hostile-*.pdf $F/control-*.pdf; do $P native $f; print "  exit status $?"; done
step trap backtrace
SPIKE_TRAPS=1 $P hostile $here/out/debug/measured.wasm $F/hostile-huge-image-jpeg.pdf 2>&1 | grep -E "^ +[0-9]+:|Caused|wasm trap" | head -20
step fuzz seed 2577
$P fuzz $W 60 2577 $F/attention-1706.03762v7.pdf $F/perf_images_jpeg_large.pdf $F/perf_codecs_jbig2.pdf \
  $F/tracemonkey.pdf $F/perf_images_scan_bilevel.pdf; print "  exit status $?"
step fuzz seed 2578
$P fuzz $W 60 2578 $F/*.pdf; print "  exit status $?"
```

### `guest/Cargo.lock`

```toml
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "ab_glyph_rasterizer"
version = "0.1.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "366ffbaa4442f4684d91e2cd7c5ea7c4ed8add41959a31447066e279e432b618"

[[package]]
name = "adler2"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"

[[package]]
name = "alloc-no-stdlib"
version = "2.0.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "cc7bb162ec39d46ab1ca8c77bf72e890535becd1751bb45f64c597edb4c8c6b3"

[[package]]
name = "alloc-stdlib"
version = "0.2.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0e76a019e91224d279006ff972f1e984179a6e9feb050adba6ce8274aef23195"
dependencies = [
 "alloc-no-stdlib",
]

[[package]]
name = "anyhow"
version = "1.0.105"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2cb931c189b85683d69a5cfad41d4d418671e1ac413dd209f3f2fc31e3cfd902"

[[package]]
name = "arrayvec"
version = "0.7.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "47a64a0fd06e123e9e3cf3ad01432af17dcab8185e8023edcf184fe696f9675d"

[[package]]
name = "autocfg"
version = "1.5.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "107d767ae7f210ff0fc54d5c3a5b82d419af40bac5d038cc0a8a85c1c9720d0c"

[[package]]
name = "bitflags"
version = "2.13.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3ded4057c258ba199e2d26386d3af3780957ecaee6c4ef4041c6b4b8b97c0b06"

[[package]]
name = "brotli"
version = "8.0.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5cc91aac060a7a1e25823bdccbfb6af1875b88f17c6daac97894eed8207166b3"
dependencies = [
 "alloc-no-stdlib",
 "alloc-stdlib",
 "brotli-decompressor",
]

[[package]]
name = "brotli-decompressor"
version = "5.0.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3a32acac15fe1967bc3986b2a6347dffc965602354ea6f450ad07e8bfd253583"
dependencies = [
 "alloc-no-stdlib",
 "alloc-stdlib",
]

[[package]]
name = "bytemuck"
version = "1.25.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "95832e849adfb21180ccb6826a99da14e5d266ae5c2e668e1602cf234f153797"
dependencies = [
 "bytemuck_derive",
]

[[package]]
name = "bytemuck_derive"
version = "1.12.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6a1f896587b6f2c069c73d2f0913e2d590c3990285cd2f0b6aa02b786b4c679c"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "cfg-if"
version = "1.0.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600"

[[package]]
name = "color"
version = "0.3.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2ec7c5eb7a16992b1904d76c517d170ab353b0e0b3d5a0c81a8a0cd1037893cf"
dependencies = [
 "bytemuck",
]

[[package]]
name = "crc32fast"
version = "1.5.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "fd9ae8fcb3ea71b0b26338b4ffb13006bb175de8fd07921089a906ce7e5e6945"
dependencies = [
 "cfg-if",
]

[[package]]
name = "equivalent"
version = "1.0.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00d174d5400e5e8fd687ad1049e2f578285fa914201b1af7e8b112a4546bd826"

[[package]]
name = "euclid"
version = "0.22.14"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f1a05365e3b1c6d1650318537c7460c6923f1abdd272ad6842baa2b509957a06"
dependencies = [
 "num-traits",
]

[[package]]
name = "fastrand"
version = "2.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "da7c62ceae207dd37ea5b845da6a0696c799f85e97da1ab5b7910be3c1c80223"

[[package]]
name = "fdeflate"
version = "0.3.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1e6853b52649d4ac5c0bd02320cddc5ba956bdb407c4b75a2c6b75bf51500f8c"
dependencies = [
 "simd-adler32",
]

[[package]]
name = "fearless_simd"
version = "1.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6a7107516a8be9a4ffe92495f3dbfe04348be0ad18f17c67a1d846511f99e599"

[[package]]
name = "fearless_simd_macros"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3e91d94c6885390b81782d7ee60fd6583b33907333a8b340de25ccf468353315"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "flate2"
version = "1.1.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "626d4928326b646e70f65ed36fc7cf9f206bdb68a0019ee7c6b4709da4e084c4"
dependencies = [
 "crc32fast",
 "miniz_oxide 0.9.1",
 "zlib-rs",
]

[[package]]
name = "foldhash"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb"

[[package]]
name = "font-types"
version = "0.12.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "835ae9d781464a79026cde387f9cbc650c9a4909d7cf7e658b127e3c35d2f35d"
dependencies = [
 "bytemuck",
]

[[package]]
name = "glifo"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9ae2e3b09ea1cc45c994a405e4d4154901d4caa867d3e1be3a02be641f62fefa"
dependencies = [
 "bytemuck",
 "foldhash",
 "hashbrown",
 "log",
 "peniko",
 "png",
 "skrifa 0.49.0",
 "smallvec",
 "vello_common",
]

[[package]]
name = "guillotiere"
version = "0.7.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6b17e70c989c36bad147b27a58d148c0741c51448aa5653436547323e524d0ab"
dependencies = [
 "euclid",
]

[[package]]
name = "hashbrown"
version = "0.17.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "735eaa21a6a5ffb2e84362faaeb90c05ba8e19797ca30428478cb6ea3a4921bc"
dependencies = [
 "foldhash",
]

[[package]]
name = "hayro"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6bedb47ffdb2c83fcd15defb207cec51560fdc3bb00a69b971d367bb0756a4c5"
dependencies = [
 "ab_glyph_rasterizer",
 "bytemuck",
 "fearless_simd",
 "hayro-interpret",
 "kurbo",
 "pic-scale",
 "rustc-hash",
 "vello_cpu",
]

[[package]]
name = "hayro-ccitt"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7386a71562102ab9cdf8c0d48b30112f0fcd44660539c6b671a1d48a91c58833"

[[package]]
name = "hayro-cmap"
version = "0.1.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "06be914cba56425c59b792fcfbb8af6ffa1e9c75c8bdb0fbca56037459c182e3"
dependencies = [
 "brotli",
 "hayro-postscript",
]

[[package]]
name = "hayro-font"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7280853684e279fa21a972f6d7da39df7a4833a055c27fa5af95412b721a6c08"
dependencies = [
 "bitflags",
 "hayro-cmap",
 "hayro-syntax",
 "kurbo",
 "phf",
 "rustc-hash",
 "siphasher",
 "skrifa 0.50.0",
]

[[package]]
name = "hayro-interpret"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "dfbe7770c59913e595be4ac3b3b05b1330d3dd9a36506f79aa38f6d42bf87d5b"
dependencies = [
 "bitflags",
 "hayro-cmap",
 "hayro-font",
 "hayro-postscript",
 "hayro-syntax",
 "kurbo",
 "moxcms",
 "rustc-hash",
 "siphasher",
 "smallvec",
]

[[package]]
name = "hayro-jbig2"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6401fb0161ebf988b07b23e5b65589f130b3aa4cc812d474af5792729f468af6"
dependencies = [
 "fearless_simd",
 "hayro-ccitt",
]

[[package]]
name = "hayro-jpeg2000"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a290bb5f51468fc428edf8099674e85ce10fdf5257d9b3cc144a3b7eb94f1776"
dependencies = [
 "fearless_simd",
]

[[package]]
name = "hayro-postscript"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bc2d80da85f31c3fdc0366431f44cfd645a9da1e242ed1f4a61f213d9765660f"

[[package]]
name = "hayro-syntax"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c55fe29b7de834c2dd0f248c06ac6f2d67e6943ddfecfc409bdba7d58fdc4f9e"
dependencies = [
 "hayro-ccitt",
 "hayro-jbig2",
 "hayro-jpeg2000",
 "memchr",
 "miniz_oxide 0.8.9",
 "rustc-hash",
 "smallvec",
 "zlib-rs",
 "zune-jpeg",
]

[[package]]
name = "heck"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2304e00983f87ffb38b55b444b5e3b60a884b5d30c0fca7d82fe33449bbe55ea"

[[package]]
name = "id-arena"
version = "2.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3d3067d79b975e8844ca9eb072e16b31c3c1c36928edf9c6789548c524d0d954"

[[package]]
name = "indexmap"
version = "2.15.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "79f7d9f3c5adb32b20c91a75e49ba642d67cf8a0c3df7432e685f2bfefa14b78"
dependencies = [
 "equivalent",
 "hashbrown",
 "serde",
 "serde_core",
]

[[package]]
name = "itoa"
version = "1.0.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4"

[[package]]
name = "kurbo"
version = "0.13.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d81955189231c3ba88324091588384f55ff31b2b651958892675a852cc0237ed"
dependencies = [
 "arrayvec",
 "euclid",
 "polycool",
 "smallvec",
]

[[package]]
name = "leb128fmt"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "09edd9e8b54e49e587e4f6295a7d29c3ea94d469cb40ab8ca70b288248a81db2"

[[package]]
name = "linebender_resource_handle"
version = "0.1.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d4a5ff6bcca6c4867b1c4fd4ef63e4db7436ef363e0ad7531d1558856bae64f4"

[[package]]
name = "log"
version = "0.4.35"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5d15f86d12da44cd8d4ec3c73984537eb7f4cadcb9776a575a0a8a05ca11005c"

[[package]]
name = "macro-string"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "59a9dbbfc75d2688ed057456ce8a3ee3f48d12eec09229f560f3643b9f275653"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "memchr"
version = "2.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4566d79b1fa17cb1520b5ec00f8d8865b2121b8e2e27a6ebbac504f45d86eb36"

[[package]]
name = "miniz_oxide"
version = "0.8.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1fa76a2c86f704bdb222d66965fb3d63269ce38518b83cb0575fca855ebb6316"
dependencies = [
 "adler2",
 "simd-adler32",
]

[[package]]
name = "miniz_oxide"
version = "0.9.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b63fbc4a50860e98e7b2aa7804ded1db5cbc3aff9193adaff57a6931bf7c4b4c"
dependencies = [
 "adler2",
 "simd-adler32",
]

[[package]]
name = "moxcms"
version = "0.8.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c43bc72de2af4ccf9054523f29f90a5d5358c7fa55b10cbed92de2208ba71191"
dependencies = [
 "num-traits",
 "pxfm",
]

[[package]]
name = "num-traits"
version = "0.2.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841"
dependencies = [
 "autocfg",
]

[[package]]
name = "once_cell"
version = "1.21.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9f7c3e4beb33f85d45ae3e3a1792185706c8e16d043238c593331cc7cd313b50"

[[package]]
name = "pdf-spike-guest"
version = "0.1.0"
dependencies = [
 "hayro",
 "wit-bindgen",
]

[[package]]
name = "peniko"
version = "0.6.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "839c8299360d2e998bdb106dc0a6cd71dcc5f4df51df1b620361bf50e283cca6"
dependencies = [
 "bytemuck",
 "color",
 "kurbo",
 "linebender_resource_handle",
 "smallvec",
]

[[package]]
name = "phf"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c1562dc717473dbaa4c1f85a36410e03c047b2e7df7f45ee938fbef64ae7fadf"
dependencies = [
 "phf_macros",
 "phf_shared",
]

[[package]]
name = "phf_generator"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "135ace3a761e564ec88c03a77317a7c6b80bb7f7135ef2544dbe054243b89737"
dependencies = [
 "fastrand",
 "phf_shared",
]

[[package]]
name = "phf_macros"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "812f032b54b1e759ccd5f8b6677695d5268c588701effba24601f6932f8269ef"
dependencies = [
 "phf_generator",
 "phf_shared",
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "phf_shared"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e57fef6bc5981e38c2ce2d63bfa546861309f875b8a75f092d1d54ae2d64f266"
dependencies = [
 "siphasher",
]

[[package]]
name = "pic-scale"
version = "0.7.17"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "45a58f792f64a1f3689df418e5dd22b6b0b6b9a9eaa054ec2781e529fcbb1fc3"
dependencies = [
 "num-traits",
 "pxfm",
]

[[package]]
name = "png"
version = "0.18.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "60769b8b31b2a9f263dae2776c37b1b28ae246943cf719eb6946a1db05128a61"
dependencies = [
 "bitflags",
 "crc32fast",
 "fdeflate",
 "flate2",
 "miniz_oxide 0.8.9",
]

[[package]]
name = "polycool"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "50596ddc09eb5ad5f75cacd40209568e66df71baf86e1499a0e99c4cff12a5a6"
dependencies = [
 "arrayvec",
]

[[package]]
name = "prettyplease"
version = "0.2.37"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "479ca8adacdd7ce8f1fb39ce9ecccbfe93a3f1344b3d0d97f20bc0196208f62b"
dependencies = [
 "proc-macro2",
 "syn 2.0.119",
]

[[package]]
name = "proc-macro2"
version = "1.0.107"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9"
dependencies = [
 "unicode-ident",
]

[[package]]
name = "pxfm"
version = "0.2.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9d5207175643fe365c695fd1305b42d6092df342c55a9e9468fed7f65b6ad54f"

[[package]]
name = "quote"
version = "1.0.47"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001"
dependencies = [
 "proc-macro2",
]

[[package]]
name = "read-fonts"
version = "0.46.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bdaa4fffe9ff3ca2c353fa9729792805b9b3e324695ff5a081f860612e81b330"
dependencies = [
 "bytemuck",
 "foldhash",
 "font-types",
 "once_cell",
 "smallvec",
 "yoke",
]

[[package]]
name = "read-fonts"
version = "0.47.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a39d2f8f681030a7bcbbcf3e8568775ac2393afd51401a2e2133ee89e3953897"
dependencies = [
 "bytemuck",
 "foldhash",
 "font-types",
 "once_cell",
 "smallvec",
 "yoke",
]

[[package]]
name = "rustc-hash"
version = "2.1.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2af34bff64b5830c0d8e220b4e63492bc310b6abc7a97cd7dd4e28899b98ffbf"

[[package]]
name = "semver"
version = "1.0.28"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8a7852d02fc848982e0c167ef163aaff9cd91dc640ba85e263cb1ce46fae51cd"

[[package]]
name = "serde"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8437a8b4601ee770ce0c773480d21c760ee62f8fd64acfa662c4ab70a984f7a9"
dependencies = [
 "serde_core",
]

[[package]]
name = "serde_core"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "10d1b8f4d9b0d838d1d99669695e4f1624eee663c864b8082bf19e9ee97d9d28"
dependencies = [
 "serde_derive",
]

[[package]]
name = "serde_derive"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b0ae7ca74a3d1f19b1f0505dd53c9be96d8f4b54175516764124da7422cfb85e"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "serde_json"
version = "1.0.157"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc"
dependencies = [
 "itoa",
 "memchr",
 "serde",
 "serde_core",
 "zmij",
]

[[package]]
name = "simd-adler32"
version = "0.3.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3a219298ac11a56ea9a6d2120044824d6f01aeb034955e7af7bc16858527deea"

[[package]]
name = "siphasher"
version = "1.0.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "54b968a05db2b6e4775083dace666558c5ebb5fce602385006c48dfe8d68454e"

[[package]]
name = "skrifa"
version = "0.49.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a7459fb60888ad9a5f367dd293fa2fb9df142cb451aa6bfd6cd66a7d6a9b739d"
dependencies = [
 "bytemuck",
 "once_cell",
 "read-fonts 0.46.0",
 "smallvec",
 "yoke",
]

[[package]]
name = "skrifa"
version = "0.50.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e85ba678a6023a063d0a78c8770f1c166674ef46af13523d05eff67430f79dfe"
dependencies = [
 "bytemuck",
 "once_cell",
 "read-fonts 0.47.0",
 "smallvec",
 "yoke",
]

[[package]]
name = "smallvec"
version = "1.16.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3244542535d5de959d90ec55d1b5ff0fd2bb7b1310223907d5f11932847f7b59"

[[package]]
name = "stable_deref_trait"
version = "1.2.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6ce2be8dc25455e1f91df71bfa12ad37d7af1092ae736f3a6cd0e37bc7810596"

[[package]]
name = "syn"
version = "2.0.119"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "872831b642d1a07999a962a351ed35b955ea2cfc8f3862091e2a240a84f17297"
dependencies = [
 "proc-macro2",
 "quote",
 "unicode-ident",
]

[[package]]
name = "syn"
version = "3.0.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79"
dependencies = [
 "proc-macro2",
 "quote",
 "unicode-ident",
]

[[package]]
name = "synstructure"
version = "0.14.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "901704edd0dfe137f1987838ee4f259e4e063c31371bdb423f7ae38ec6f77f02"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "thiserror"
version = "2.0.21"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "09e52cb86a36cede5cb101bf8908837b3e4c6e5e59fe7fd85c23fb56200d189e"
dependencies = [
 "thiserror-impl",
]

[[package]]
name = "thiserror-impl"
version = "2.0.21"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "fe5197923287db20a58125f0bc85c062f7f2c892de97b18c356f9efb14b28524"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "unicode-ident"
version = "1.0.27"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563"

[[package]]
name = "unicode-xid"
version = "0.2.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ebc1c04c71510c7f702b52b7c350734c9ff1295c464a03335b00bb84fc54f853"

[[package]]
name = "vello_common"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6d9447018538224861c1bd825471dcc67ffa973c97de666bf6296b72dbb2f166"
dependencies = [
 "bytemuck",
 "fearless_simd",
 "fearless_simd_macros",
 "guillotiere",
 "log",
 "peniko",
 "png",
 "smallvec",
 "thiserror",
]

[[package]]
name = "vello_cpu"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5d6b3db720c5d3aa8783cb1c042d8a77142df70bd0f742dc9005f6d6efe33ebf"
dependencies = [
 "bytemuck",
 "fearless_simd",
 "fearless_simd_macros",
 "glifo",
 "hashbrown",
 "png",
 "vello_common",
]

[[package]]
name = "wasm-encoder"
version = "0.247.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "30b6733b8b91d010a6ac5b0fb237dc46a19650bc4c67db66857e2e787d437204"
dependencies = [
 "leb128fmt",
 "wasmparser",
]

[[package]]
name = "wasm-metadata"
version = "0.247.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "665fe59e56cc9b419ca6fcca56673e3421d1a5011e3b65caf6b726fd9e041d10"
dependencies = [
 "anyhow",
 "indexmap",
 "wasm-encoder",
 "wasmparser",
]

[[package]]
name = "wasmparser"
version = "0.247.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8e6fb4c2bee46c5ea4d40f8cdb5c131725cd976718ec56f1c8e82fbde5fa2a80"
dependencies = [
 "bitflags",
 "hashbrown",
 "indexmap",
 "semver",
]

[[package]]
name = "wit-bindgen"
version = "0.57.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1ebf944e87a7c253233ad6766e082e3cd714b5d03812acc24c318f549614536e"
dependencies = [
 "bitflags",
 "wit-bindgen-rust-macro",
]

[[package]]
name = "wit-bindgen-core"
version = "0.57.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "02dee27a2dc20d1008016c742ec9fc6ea498492994ba3750be7454cbc97ff04c"
dependencies = [
 "anyhow",
 "heck",
 "wit-parser",
]

[[package]]
name = "wit-bindgen-rust"
version = "0.57.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b5007dae772945b7a5003d69d90a3a4a78929d41f19d004e980c4259a6af4484"
dependencies = [
 "anyhow",
 "heck",
 "indexmap",
 "prettyplease",
 "syn 2.0.119",
 "wasm-metadata",
 "wit-bindgen-core",
 "wit-component",
]

[[package]]
name = "wit-bindgen-rust-macro"
version = "0.57.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "af9237d678e3513ad24e96fe98beacdc0db6405284ba2a2400418cf0d42caa89"
dependencies = [
 "anyhow",
 "macro-string",
 "prettyplease",
 "proc-macro2",
 "quote",
 "syn 2.0.119",
 "wit-bindgen-core",
 "wit-bindgen-rust",
]

[[package]]
name = "wit-component"
version = "0.247.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9d567162a6b9843080e5e0053f696623ff694bae8ae017c9ec536d1873bbe3d8"
dependencies = [
 "anyhow",
 "bitflags",
 "indexmap",
 "log",
 "serde",
 "serde_derive",
 "serde_json",
 "wasm-encoder",
 "wasm-metadata",
 "wasmparser",
 "wit-parser",
]

[[package]]
name = "wit-parser"
version = "0.247.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8ffe4064318cdf3c08cb99343b44c039fcefe61ccdf58aa9975285f13d74d1fc"
dependencies = [
 "anyhow",
 "hashbrown",
 "id-arena",
 "indexmap",
 "log",
 "semver",
 "serde",
 "serde_derive",
 "serde_json",
 "unicode-xid",
 "wasmparser",
]

[[package]]
name = "yoke"
version = "0.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "417ef3fcf6c300b7dbd25c85531a746931c02ad536f3cf4786ed1e88223340b3"
dependencies = [
 "stable_deref_trait",
 "yoke-derive",
 "zerofrom",
]

[[package]]
name = "yoke-derive"
version = "0.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ec8ebde2db3681e8c9980cc27822030e68752690ddfa9473e739aeb4dbde6d71"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
 "synstructure",
]

[[package]]
name = "zerofrom"
version = "0.1.8"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0ec05a11813ea801ff6d75110ad09cd0824ddba17dfe17128ea0d5f68e6c5272"
dependencies = [
 "zerofrom-derive",
]

[[package]]
name = "zerofrom-derive"
version = "0.1.8"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f75b4683f6c7f45248d4d64056a24298c6281e0993356d7d1b4a1a962ef10d4a"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
 "synstructure",
]

[[package]]
name = "zlib-rs"
version = "0.6.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7e4ed0bf7436019eef56a2c8f4a7a7b420b63852ef94040b93a82877682feb14"

[[package]]
name = "zmij"
version = "1.0.23"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b"

[[package]]
name = "zune-core"
version = "0.5.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3514e5fd6f1c692bc739bae3db0800e91556c305919b06c4d757f69be1da4453"

[[package]]
name = "zune-jpeg"
version = "0.5.17"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6eb1cee40a2340f6da285a47e41ff72a40a3a62b23ded56a1612683014489165"
dependencies = [
 "zune-core",
]
```

### `host/Cargo.lock`

```toml
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "ab_glyph_rasterizer"
version = "0.1.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "366ffbaa4442f4684d91e2cd7c5ea7c4ed8add41959a31447066e279e432b618"

[[package]]
name = "addr2line"
version = "0.26.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "59317f77929f0e679d39364702289274de2f0f0b22cbf50b2b8cff2169a0b27a"
dependencies = [
 "gimli",
]

[[package]]
name = "adler2"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"

[[package]]
name = "alloc-no-stdlib"
version = "2.0.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "cc7bb162ec39d46ab1ca8c77bf72e890535becd1751bb45f64c597edb4c8c6b3"

[[package]]
name = "alloc-stdlib"
version = "0.2.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0e76a019e91224d279006ff972f1e984179a6e9feb050adba6ce8274aef23195"
dependencies = [
 "alloc-no-stdlib",
]

[[package]]
name = "allocator-api2"
version = "0.2.22"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "57b212daf2e827b1ccdd778b7eb48ba433e58cb0e4f27b43cd6b7a608425a014"

[[package]]
name = "ambient-authority"
version = "0.0.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e9d4ee0d472d1cd2e28c97dfa124b3d8d992e10eb0a035f33f5d12e3a177ba3b"

[[package]]
name = "anyhow"
version = "1.0.105"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2cb931c189b85683d69a5cfad41d4d418671e1ac413dd209f3f2fc31e3cfd902"

[[package]]
name = "arbitrary"
version = "1.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bc62ac97cc33321f50863d514c3bc38a453947a8f9e781137e47c7401020aed"

[[package]]
name = "arrayvec"
version = "0.7.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "47a64a0fd06e123e9e3cf3ad01432af17dcab8185e8023edcf184fe696f9675d"

[[package]]
name = "async-trait"
version = "0.1.92"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "82f6aeea286b8eb4dd3431a1be1b59d290ace00f5bfd8e2a159bc2a05e2c1667"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "autocfg"
version = "1.5.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "107d767ae7f210ff0fc54d5c3a5b82d419af40bac5d038cc0a8a85c1c9720d0c"

[[package]]
name = "bitflags"
version = "2.13.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3ded4057c258ba199e2d26386d3af3780957ecaee6c4ef4041c6b4b8b97c0b06"

[[package]]
name = "block-buffer"
version = "0.10.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3078c7629b62d3f0439517fa394996acacc5cbc91c5a20d8c658e77abd503a71"
dependencies = [
 "generic-array",
]

[[package]]
name = "brotli"
version = "8.0.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5cc91aac060a7a1e25823bdccbfb6af1875b88f17c6daac97894eed8207166b3"
dependencies = [
 "alloc-no-stdlib",
 "alloc-stdlib",
 "brotli-decompressor",
]

[[package]]
name = "brotli-decompressor"
version = "5.0.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3a32acac15fe1967bc3986b2a6347dffc965602354ea6f450ad07e8bfd253583"
dependencies = [
 "alloc-no-stdlib",
 "alloc-stdlib",
]

[[package]]
name = "bumpalo"
version = "3.20.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "87a0cf66fd1eb2fb7b822cb78370d82303750809bc6ba855f3f58e517d3238db"
dependencies = [
 "allocator-api2",
]

[[package]]
name = "bytemuck"
version = "1.25.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "95832e849adfb21180ccb6826a99da14e5d266ae5c2e668e1602cf234f153797"
dependencies = [
 "bytemuck_derive",
]

[[package]]
name = "bytemuck_derive"
version = "1.12.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6a1f896587b6f2c069c73d2f0913e2d590c3990285cd2f0b6aa02b786b4c679c"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "bytes"
version = "1.12.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "776dfebd015e2d8732c684a2c71003674ccb49457b539b9e82151ba38e96dd7c"

[[package]]
name = "cap-primitives"
version = "4.0.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8b5f74729fd2f44701d1a8eb47e906cdb3ccd9ec0f02baad85a744b791940b18"
dependencies = [
 "ambient-authority",
 "fs-set-times",
 "io-extras",
 "io-lifetimes 3.0.2",
 "ipnet",
 "maybe-owned",
 "rustix",
 "rustix-linux-procfs",
 "windows-sys 0.61.2",
 "winx",
]

[[package]]
name = "cc"
version = "1.14.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e2c83b047f9bcb5587644e37662f4d130495e397921920a78a9f7508bb9f9fc9"
dependencies = [
 "find-msvc-tools",
 "shlex",
]

[[package]]
name = "cfg-if"
version = "1.0.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600"

[[package]]
name = "chacha20"
version = "0.10.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "65c35e4b699c7e15ccbe7ee35c005e4fc0a278d22238a2857e6ce2dadeda1b06"
dependencies = [
 "cfg-if",
 "cpufeatures 0.3.2",
 "rand_core",
]

[[package]]
name = "cobs"
version = "0.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0fa961b519f0b462e3a3b4a34b64d119eeaca1d59af726fe450bbba07a9fc0a1"
dependencies = [
 "thiserror 2.0.21",
]

[[package]]
name = "color"
version = "0.3.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2ec7c5eb7a16992b1904d76c517d170ab353b0e0b3d5a0c81a8a0cd1037893cf"
dependencies = [
 "bytemuck",
]

[[package]]
name = "core_detect"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7f8f80099a98041a3d1622845c271458a2d73e688351bf3cb999266764b81d48"

[[package]]
name = "cpp_demangle"
version = "0.5.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0667304c32ea56cb4cd6d2d7c0cfe9a2f8041229db8c033af7f8d69492429def"
dependencies = [
 "cfg-if",
]

[[package]]
name = "cpufeatures"
version = "0.2.17"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "59ed5838eebb26a2bb2e58f6d5b5316989ae9d08bab10e0e6d103e656d1b0280"
dependencies = [
 "libc",
]

[[package]]
name = "cpufeatures"
version = "0.3.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "792875f53bfca91efff5671af88fdc4e2522c9f2252002f23045316c3aaaba4f"
dependencies = [
 "libc",
]

[[package]]
name = "cranelift-assembler-x64"
version = "0.135.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3e47c69ebe7c131d863ea4c02108172896eda698e6c6860209d87bf99a2ab9b6"
dependencies = [
 "cranelift-assembler-x64-meta",
]

[[package]]
name = "cranelift-assembler-x64-meta"
version = "0.135.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4454f050afe9e7ffed5e8ccd672fed5a5a1ed1b23276f0c67d24387321ad65d2"
dependencies = [
 "cranelift-srcgen",
]

[[package]]
name = "cranelift-bforest"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "623f68af32e80294d3b979a94c06d56124891cb6d1fe9a125535cdc5d618505a"
dependencies = [
 "cranelift-entity",
 "wasmtime-internal-core",
]

[[package]]
name = "cranelift-bitset"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9787d9909b83e3285efd86d3bed3957ea93d8f5a6aedb0598fb474ea019ec187"
dependencies = [
 "serde",
 "serde_derive",
 "wasmtime-internal-core",
]

[[package]]
name = "cranelift-codegen"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d88b15d1e66baf56ca818720083a0a2da977bd5f64753e230baf75b445e9198d"
dependencies = [
 "bumpalo",
 "cranelift-assembler-x64",
 "cranelift-bforest",
 "cranelift-bitset",
 "cranelift-codegen-meta",
 "cranelift-codegen-shared",
 "cranelift-control",
 "cranelift-entity",
 "cranelift-isle",
 "gimli",
 "hashbrown 0.17.2",
 "libm",
 "log",
 "postcard",
 "pulley-interpreter",
 "regalloc2",
 "rustc-hash",
 "serde",
 "serde_derive",
 "sha2",
 "smallvec",
 "target-lexicon",
 "wasmtime-internal-core",
]

[[package]]
name = "cranelift-codegen-meta"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f7d6ac2b767fac71add05f2f83d40529e41aa547c2e0d50b5baeaeb048cb5d71"
dependencies = [
 "cranelift-assembler-x64-meta",
 "cranelift-codegen-shared",
 "cranelift-srcgen",
 "heck",
 "pulley-interpreter",
]

[[package]]
name = "cranelift-codegen-shared"
version = "0.135.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bd40b8bc093a0e602e96007dfb922d667030a750244dbb090f9eb04016f5d476"

[[package]]
name = "cranelift-control"
version = "0.135.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6f433530f5a1d466da7c142745460ca58730157b621d854e3b6e5362024b6961"
dependencies = [
 "arbitrary",
]

[[package]]
name = "cranelift-entity"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d76fca35f3d807525c4fbd84907641d20a148f4b4b498b25716feb2500aa8088"
dependencies = [
 "cranelift-bitset",
 "serde",
 "serde_derive",
 "wasmtime-internal-core",
]

[[package]]
name = "cranelift-frontend"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "85008f31bc7451eff816da043172858760b028bcb395b821a435284b395a1882"
dependencies = [
 "cranelift-codegen",
 "hashbrown 0.17.2",
 "log",
 "smallvec",
 "target-lexicon",
]

[[package]]
name = "cranelift-isle"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0b656e66f121bf33cc58adf734b681de36af65cb334cfec26fe2674d1e8f56cc"

[[package]]
name = "cranelift-native"
version = "0.135.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5f7365bbcb8a5bc1682cbc98d09405f6f4d3839ef9855201d65842baa2801574"
dependencies = [
 "cranelift-codegen",
 "libc",
 "target-lexicon",
]

[[package]]
name = "cranelift-srcgen"
version = "0.135.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8c69d2f8978c83c433dd156570a5511469bd0df0d70767fee51322c3a838c0b5"

[[package]]
name = "crc32fast"
version = "1.5.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "fd9ae8fcb3ea71b0b26338b4ffb13006bb175de8fd07921089a906ce7e5e6945"
dependencies = [
 "cfg-if",
]

[[package]]
name = "crypto-common"
version = "0.1.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "78c8292055d1c1df0cce5d180393dc8cce0abec0a7102adb6c7b1eef6016d60a"
dependencies = [
 "generic-array",
 "typenum",
]

[[package]]
name = "digest"
version = "0.10.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9ed9a281f7bc9b7576e61468ba615a66a5c8cfdff42420a70aa82701a3b1e292"
dependencies = [
 "block-buffer",
 "crypto-common",
]

[[package]]
name = "displaydoc"
version = "0.2.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c6232dd377dcc64799954cbd3a9bb882e9cdc1308ccd87b1c098f1fb2eaf82a8"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "either"
version = "1.19.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0e9c71c2167ca323c882b99918929403426e2373ea17242ff5653e0d5e1058be"

[[package]]
name = "embedded-io"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ef1a6892d9eef45c8fa6b9e0086428a2cca8491aca8f787c534a3d6d0bcb3ced"

[[package]]
name = "embedded-io"
version = "0.6.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "edd0f118536f44f5ccd48bcb8b111bdc3de888b58c74639dfb034a357d0f206d"

[[package]]
name = "encoding_rs"
version = "0.8.44"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "89253175e704ab869b04f9db224d38630e0211a53841a79181deae0889e169f5"
dependencies = [
 "cfg-if",
 "core_detect",
 "multiversion_no_op",
 "rustversion",
 "scopeguard",
 "simdutf8",
]

[[package]]
name = "equivalent"
version = "1.0.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00d174d5400e5e8fd687ad1049e2f578285fa914201b1af7e8b112a4546bd826"

[[package]]
name = "errno"
version = "0.3.15"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e35d6e78f4cebb90e51d543db8fe41528851d6deeef6ef21ebd4bfdc1e784776"
dependencies = [
 "libc",
 "windows-sys 0.61.2",
]

[[package]]
name = "euclid"
version = "0.22.14"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f1a05365e3b1c6d1650318537c7460c6923f1abdd272ad6842baa2b509957a06"
dependencies = [
 "num-traits",
]

[[package]]
name = "fastrand"
version = "2.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "da7c62ceae207dd37ea5b845da6a0696c799f85e97da1ab5b7910be3c1c80223"

[[package]]
name = "fdeflate"
version = "0.3.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1e6853b52649d4ac5c0bd02320cddc5ba956bdb407c4b75a2c6b75bf51500f8c"
dependencies = [
 "simd-adler32",
]

[[package]]
name = "fearless_simd"
version = "1.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6a7107516a8be9a4ffe92495f3dbfe04348be0ad18f17c67a1d846511f99e599"

[[package]]
name = "fearless_simd_macros"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3e91d94c6885390b81782d7ee60fd6583b33907333a8b340de25ccf468353315"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "find-msvc-tools"
version = "0.1.18"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4bdf85a5bc8b49a7a104626cda0d7687a65acf630529b5486b88f92a0d1160c1"

[[package]]
name = "flate2"
version = "1.1.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "626d4928326b646e70f65ed36fc7cf9f206bdb68a0019ee7c6b4709da4e084c4"
dependencies = [
 "crc32fast",
 "miniz_oxide 0.9.1",
 "zlib-rs",
]

[[package]]
name = "fnv"
version = "1.0.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3f9eec918d3f24069decb9af1554cad7c880e2da24a9afd88aca000531ab82c1"

[[package]]
name = "foldhash"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb"

[[package]]
name = "font-types"
version = "0.12.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "835ae9d781464a79026cde387f9cbc650c9a4909d7cf7e658b127e3c35d2f35d"
dependencies = [
 "bytemuck",
]

[[package]]
name = "form_urlencoded"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "afa489199eaffb1211795df1c6236ce1ad0d41a6fa45250add73e3b02420f06e"
dependencies = [
 "percent-encoding",
]

[[package]]
name = "fs-set-times"
version = "0.20.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7faf4684e58845f735514afb09ff7404ab7c26faf9f4d84dbc783a691256ee07"
dependencies = [
 "io-lifetimes 2.0.4",
 "rustix",
 "windows-sys 0.101.0",
]

[[package]]
name = "futures"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9a31d2a3fbaaeb2af2368bbdd904aa8e812d3c04a1ee10d3171f52d556e5d0a3"
dependencies = [
 "futures-channel",
 "futures-core",
 "futures-io",
 "futures-sink",
 "futures-task",
 "futures-util",
]

[[package]]
name = "futures-channel"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b1f9e3d69d39e4862ffed03ed071a76f9a13ba1d9109d355b0f0aa6b15e393c4"
dependencies = [
 "futures-core",
 "futures-sink",
]

[[package]]
name = "futures-core"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "92d699e522242e69e3003b94ecc1f960f3a5e015aa7c5d7486e65ad01dd94f5e"

[[package]]
name = "futures-io"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "53c0fa8157de1303bfffdaa1cc2a673bfffb60102f76b0ef4441659124373fed"

[[package]]
name = "futures-sink"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1944426bf7d03f1d14f708785e4b33efd750b36d48a157b836b3efc15ede8e1d"

[[package]]
name = "futures-task"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "cd417de3d1d015fc3bfd2b1ea46dfc7bab72ef86f1cc7cc9c78e728b34a6d1fd"

[[package]]
name = "futures-util"
version = "0.3.34"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0d50a92467f8ba5dd6e3ee5d4bd04d73ab2e4e1c44474a0674821dfce14b79bc"
dependencies = [
 "futures-channel",
 "futures-core",
 "futures-io",
 "futures-sink",
 "futures-task",
 "memchr",
 "pin-project-lite",
 "slab",
]

[[package]]
name = "generic-array"
version = "0.14.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "85649ca51fd72272d7821adaf274ad91c288277713d9c18820d8499a7ff69e9a"
dependencies = [
 "typenum",
 "version_check",
]

[[package]]
name = "getrandom"
version = "0.4.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5f75376cdd048a779756122d303fbc591883b726d51683b0d6f681990d188f3f"
dependencies = [
 "cfg-if",
 "libc",
 "r-efi",
 "rand_core",
]

[[package]]
name = "gimli"
version = "0.33.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0bf7f043f89559805f8c7cacc432749b2fa0d0a0a9ee46ce47164ed5ba7f126c"
dependencies = [
 "fnv",
 "hashbrown 0.16.1",
 "indexmap",
 "stable_deref_trait",
]

[[package]]
name = "glifo"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9ae2e3b09ea1cc45c994a405e4d4154901d4caa867d3e1be3a02be641f62fefa"
dependencies = [
 "bytemuck",
 "foldhash",
 "hashbrown 0.17.2",
 "log",
 "peniko",
 "png",
 "skrifa 0.49.0",
 "smallvec",
 "vello_common",
]

[[package]]
name = "guillotiere"
version = "0.7.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6b17e70c989c36bad147b27a58d148c0741c51448aa5653436547323e524d0ab"
dependencies = [
 "euclid",
]

[[package]]
name = "hashbrown"
version = "0.16.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "841d1cc9bed7f9236f321df977030373f4a4163ae1a7dbfe1a51a2c1a51d9100"

[[package]]
name = "hashbrown"
version = "0.17.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "735eaa21a6a5ffb2e84362faaeb90c05ba8e19797ca30428478cb6ea3a4921bc"
dependencies = [
 "foldhash",
 "serde",
 "serde_core",
]

[[package]]
name = "hayro"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6bedb47ffdb2c83fcd15defb207cec51560fdc3bb00a69b971d367bb0756a4c5"
dependencies = [
 "ab_glyph_rasterizer",
 "bytemuck",
 "fearless_simd",
 "hayro-interpret",
 "kurbo",
 "pic-scale",
 "rustc-hash",
 "vello_cpu",
]

[[package]]
name = "hayro-ccitt"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7386a71562102ab9cdf8c0d48b30112f0fcd44660539c6b671a1d48a91c58833"

[[package]]
name = "hayro-cmap"
version = "0.1.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "06be914cba56425c59b792fcfbb8af6ffa1e9c75c8bdb0fbca56037459c182e3"
dependencies = [
 "brotli",
 "hayro-postscript",
]

[[package]]
name = "hayro-font"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7280853684e279fa21a972f6d7da39df7a4833a055c27fa5af95412b721a6c08"
dependencies = [
 "bitflags",
 "hayro-cmap",
 "hayro-syntax",
 "kurbo",
 "phf",
 "rustc-hash",
 "siphasher",
 "skrifa 0.50.0",
]

[[package]]
name = "hayro-interpret"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "dfbe7770c59913e595be4ac3b3b05b1330d3dd9a36506f79aa38f6d42bf87d5b"
dependencies = [
 "bitflags",
 "hayro-cmap",
 "hayro-font",
 "hayro-postscript",
 "hayro-syntax",
 "kurbo",
 "moxcms",
 "rustc-hash",
 "siphasher",
 "smallvec",
]

[[package]]
name = "hayro-jbig2"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6401fb0161ebf988b07b23e5b65589f130b3aa4cc812d474af5792729f468af6"
dependencies = [
 "fearless_simd",
 "hayro-ccitt",
]

[[package]]
name = "hayro-jpeg2000"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a290bb5f51468fc428edf8099674e85ce10fdf5257d9b3cc144a3b7eb94f1776"
dependencies = [
 "fearless_simd",
]

[[package]]
name = "hayro-postscript"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bc2d80da85f31c3fdc0366431f44cfd645a9da1e242ed1f4a61f213d9765660f"

[[package]]
name = "hayro-syntax"
version = "0.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c55fe29b7de834c2dd0f248c06ac6f2d67e6943ddfecfc409bdba7d58fdc4f9e"
dependencies = [
 "hayro-ccitt",
 "hayro-jbig2",
 "hayro-jpeg2000",
 "memchr",
 "miniz_oxide 0.8.9",
 "rustc-hash",
 "smallvec",
 "zlib-rs",
 "zune-jpeg",
]

[[package]]
name = "heck"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2304e00983f87ffb38b55b444b5e3b60a884b5d30c0fca7d82fe33449bbe55ea"

[[package]]
name = "icu_collections"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "fe090a42a0d3140fed8c63263ed1fecc02422cb2f4bfe55cd8de2de1b8e105dd"
dependencies = [
 "displaydoc",
 "potential_utf",
 "utf8_iter",
 "yoke",
 "zerofrom",
 "zerovec",
]

[[package]]
name = "icu_locale_core"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "25d29b57c17c6528d0dc4c2141cfa2d08200465acb537a3909c8b9b8a4a984c0"
dependencies = [
 "displaydoc",
 "litemap",
 "tinystr",
 "writeable",
 "zerovec",
]

[[package]]
name = "icu_normalizer"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "404a3b8c486f205c87fe7f23ab6894d84a4ad76d6e4671ae1981ba7def87c599"
dependencies = [
 "icu_collections",
 "icu_normalizer_data",
 "icu_properties",
 "icu_provider",
 "smallvec",
 "zerovec",
]

[[package]]
name = "icu_normalizer_data"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "20f0088bfb7441f7a37fa0c9e20cb1e9cba1cac6b9ce8cd2a6dc44294f8e8cbc"

[[package]]
name = "icu_properties"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2ea83d991c56158f7cf898bf86436c1dfe7c07ee82fe88951f2695c9f37a379f"
dependencies = [
 "displaydoc",
 "icu_collections",
 "icu_locale_core",
 "icu_properties_data",
 "icu_provider",
 "zerotrie",
 "zerovec",
]

[[package]]
name = "icu_properties_data"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b98f29af82d02b163fe50161388350e743bb3107cc8e8c2f7314cb505faddfcf"

[[package]]
name = "icu_provider"
version = "2.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "413099315636c588ee8f011190b329b971a09a8fae9d157e01dcae8379468514"
dependencies = [
 "displaydoc",
 "icu_locale_core",
 "writeable",
 "yoke",
 "zerofrom",
 "zerotrie",
 "zerovec",
]

[[package]]
name = "id-arena"
version = "2.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3d3067d79b975e8844ca9eb072e16b31c3c1c36928edf9c6789548c524d0d954"

[[package]]
name = "idna"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3b0875f23caa03898994f6ddc501886a45c7d3d62d04d2d90788d47be1b1e4de"
dependencies = [
 "idna_adapter",
 "smallvec",
 "utf8_iter",
]

[[package]]
name = "idna_adapter"
version = "1.2.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "cb68373c0d6620ef8105e855e7745e18b0d00d3bdb07fb532e434244cdb9a714"
dependencies = [
 "icu_normalizer",
 "icu_properties",
]

[[package]]
name = "indexmap"
version = "2.15.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "79f7d9f3c5adb32b20c91a75e49ba642d67cf8a0c3df7432e685f2bfefa14b78"
dependencies = [
 "equivalent",
 "hashbrown 0.17.2",
 "serde",
 "serde_core",
]

[[package]]
name = "io-extras"
version = "0.19.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "174362052ac8354d7e0c8be593872c476f204f83e6c4987d9ba760a3d801de26"
dependencies = [
 "io-lifetimes 3.0.2",
 "windows-sys 0.101.0",
]

[[package]]
name = "io-lifetimes"
version = "2.0.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "06432fb54d3be7964ecd3649233cddf80db2832f47fec34c01f65b3d9d774983"

[[package]]
name = "io-lifetimes"
version = "3.0.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b28156deaa5fb6c0f06c23351eefb194a4bc8e3a0e934c3cb13ff8496aa30481"

[[package]]
name = "ipnet"
version = "2.12.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "007d6e6b91097094791302ccc6cd0588e0700ddac5c6829035bcd71eff4dc433"

[[package]]
name = "itertools"
version = "0.14.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2b192c782037fadd9cfa75548310488aabdbf3d2da73885b31bd0abd03351285"
dependencies = [
 "either",
]

[[package]]
name = "itoa"
version = "1.0.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4"

[[package]]
name = "kurbo"
version = "0.13.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d81955189231c3ba88324091588384f55ff31b2b651958892675a852cc0237ed"
dependencies = [
 "arrayvec",
 "euclid",
 "polycool",
 "smallvec",
]

[[package]]
name = "leb128"
version = "0.2.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c83bff1d572d6b9aeef67ddfc8448e4a3737909cb28e81f97c791b9018703e52"

[[package]]
name = "leb128fmt"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "09edd9e8b54e49e587e4f6295a7d29c3ea94d469cb40ab8ca70b288248a81db2"

[[package]]
name = "libc"
version = "0.2.191"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a"

[[package]]
name = "libm"
version = "0.2.16"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b6d2cec3eae94f9f509c767b45932f1ada8350c4bdb85af2fcab4a3c14807981"

[[package]]
name = "linebender_resource_handle"
version = "0.1.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d4a5ff6bcca6c4867b1c4fd4ef63e4db7436ef363e0ad7531d1558856bae64f4"

[[package]]
name = "linux-raw-sys"
version = "0.12.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "32a66949e030da00e8c7d4434b251670a91556f4144941d37452769c25d58a53"

[[package]]
name = "litemap"
version = "0.8.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "47d9d19d1d6efa0109d2f65ff4c85cddd50bd572e5a00127ab10987290bcefae"

[[package]]
name = "log"
version = "0.4.35"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5d15f86d12da44cd8d4ec3c73984537eb7f4cadcb9776a575a0a8a05ca11005c"

[[package]]
name = "mach2"
version = "0.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "dae608c151f68243f2b000364e1f7b186d9c29845f7d2d85bd31b9ad77ad552b"

[[package]]
name = "maybe-owned"
version = "0.3.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4facc753ae494aeb6e3c22f839b158aebd4f9270f55cd3c79906c45476c47ab4"

[[package]]
name = "memchr"
version = "2.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4566d79b1fa17cb1520b5ec00f8d8865b2121b8e2e27a6ebbac504f45d86eb36"

[[package]]
name = "memfd"
version = "0.6.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "57804b2c9b69967f1536a56f86297e367a33b19e98852ed624b84551cdbc0d90"
dependencies = [
 "rustix",
]

[[package]]
name = "miniz_oxide"
version = "0.8.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1fa76a2c86f704bdb222d66965fb3d63269ce38518b83cb0575fca855ebb6316"
dependencies = [
 "adler2",
 "simd-adler32",
]

[[package]]
name = "miniz_oxide"
version = "0.9.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b63fbc4a50860e98e7b2aa7804ded1db5cbc3aff9193adaff57a6931bf7c4b4c"
dependencies = [
 "adler2",
 "simd-adler32",
]

[[package]]
name = "mio"
version = "1.2.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2cdc282e00476816b4c0672d24e3cbf09caf9fef4916d8910fd9ffcefaebdc0b"
dependencies = [
 "libc",
 "wasi",
 "windows-sys 0.61.2",
]

[[package]]
name = "moxcms"
version = "0.8.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c43bc72de2af4ccf9054523f29f90a5d5358c7fa55b10cbed92de2208ba71191"
dependencies = [
 "num-traits",
 "pxfm",
]

[[package]]
name = "multiversion_no_op"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "743fb55ba31b18fb1ecef6bdc9aa2743314978ac084044301a7eee33fb99a20d"

[[package]]
name = "num-traits"
version = "0.2.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841"
dependencies = [
 "autocfg",
]

[[package]]
name = "object"
version = "0.39.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2e5a6c098c7a3b6547378093f5cc30bc54fd361ce711e05293a5cc589562739b"
dependencies = [
 "crc32fast",
 "hashbrown 0.17.2",
 "indexmap",
 "memchr",
]

[[package]]
name = "once_cell"
version = "1.21.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9f7c3e4beb33f85d45ae3e3a1792185706c8e16d043238c593331cc7cd313b50"

[[package]]
name = "pdf-spike-host"
version = "0.1.0"
dependencies = [
 "hayro",
 "libc",
 "tokio",
 "wasmtime",
 "wasmtime-wasi",
]

[[package]]
name = "peniko"
version = "0.6.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "839c8299360d2e998bdb106dc0a6cd71dcc5f4df51df1b620361bf50e283cca6"
dependencies = [
 "bytemuck",
 "color",
 "kurbo",
 "linebender_resource_handle",
 "smallvec",
]

[[package]]
name = "percent-encoding"
version = "2.3.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9b4f627cb1b25917193a259e49bdad08f671f8d9708acfd5fe0a8c1455d87220"

[[package]]
name = "phf"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c1562dc717473dbaa4c1f85a36410e03c047b2e7df7f45ee938fbef64ae7fadf"
dependencies = [
 "phf_macros",
 "phf_shared",
]

[[package]]
name = "phf_generator"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "135ace3a761e564ec88c03a77317a7c6b80bb7f7135ef2544dbe054243b89737"
dependencies = [
 "fastrand",
 "phf_shared",
]

[[package]]
name = "phf_macros"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "812f032b54b1e759ccd5f8b6677695d5268c588701effba24601f6932f8269ef"
dependencies = [
 "phf_generator",
 "phf_shared",
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "phf_shared"
version = "0.13.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e57fef6bc5981e38c2ce2d63bfa546861309f875b8a75f092d1d54ae2d64f266"
dependencies = [
 "siphasher",
]

[[package]]
name = "pic-scale"
version = "0.7.17"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "45a58f792f64a1f3689df418e5dd22b6b0b6b9a9eaa054ec2781e529fcbb1fc3"
dependencies = [
 "num-traits",
 "pxfm",
]

[[package]]
name = "pin-project-lite"
version = "0.2.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f120c8d5021b34abd2f2ffd7ee96687cbcd6c54a3e68d86b6169f4a5cd480ffe"

[[package]]
name = "png"
version = "0.18.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "60769b8b31b2a9f263dae2776c37b1b28ae246943cf719eb6946a1db05128a61"
dependencies = [
 "bitflags",
 "crc32fast",
 "fdeflate",
 "flate2",
 "miniz_oxide 0.8.9",
]

[[package]]
name = "polycool"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "50596ddc09eb5ad5f75cacd40209568e66df71baf86e1499a0e99c4cff12a5a6"
dependencies = [
 "arrayvec",
]

[[package]]
name = "postcard"
version = "1.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5431b3dcfdf6d1985c87d11f267a171c0dec0a8cd544c6727b747d36365f1fca"
dependencies = [
 "cobs",
 "embedded-io 0.4.0",
 "embedded-io 0.6.1",
 "serde",
]

[[package]]
name = "potential_utf"
version = "0.1.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d83eb9bc6d8e5cf568e7a1101d60ee05e81ed50ea106026f3d18deeb046d7661"
dependencies = [
 "zerovec",
]

[[package]]
name = "proc-macro2"
version = "1.0.107"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9"
dependencies = [
 "unicode-ident",
]

[[package]]
name = "pulley-interpreter"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "d1510b66d7a8c8bd9f906bea02fcc90c2ca72e34c9620ae23180d55037c2f833"
dependencies = [
 "cranelift-bitset",
 "log",
 "pulley-macros",
 "wasmtime-internal-core",
]

[[package]]
name = "pulley-macros"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "05d8e379d86b1edcfbad8cc4cbde6cd24c23e687bbc2ca9f5550b2135b43d434"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "pxfm"
version = "0.2.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9d5207175643fe365c695fd1305b42d6092df342c55a9e9468fed7f65b6ad54f"

[[package]]
name = "quote"
version = "1.0.47"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001"
dependencies = [
 "proc-macro2",
]

[[package]]
name = "r-efi"
version = "7.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "985ede7b27e96936c369ba18787c9178af0ef38d130792fc88e936242a7071c4"

[[package]]
name = "rand"
version = "0.10.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c3c39e495a89562f371647a166266ac5e2e5e1734a9961edbf41222eab2697d7"
dependencies = [
 "chacha20",
 "getrandom",
 "rand_core",
]

[[package]]
name = "rand_core"
version = "0.10.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "63b8176103e19a2643978565ca18b50549f6101881c443590420e4dc998a3c69"

[[package]]
name = "read-fonts"
version = "0.46.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bdaa4fffe9ff3ca2c353fa9729792805b9b3e324695ff5a081f860612e81b330"
dependencies = [
 "bytemuck",
 "foldhash",
 "font-types",
 "once_cell",
 "smallvec",
 "yoke",
]

[[package]]
name = "read-fonts"
version = "0.47.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a39d2f8f681030a7bcbbcf3e8568775ac2393afd51401a2e2133ee89e3953897"
dependencies = [
 "bytemuck",
 "foldhash",
 "font-types",
 "once_cell",
 "smallvec",
 "yoke",
]

[[package]]
name = "regalloc2"
version = "0.15.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f96f9aafc8017a29aac9910047746450f7379d9e9bb9c7dae1cf6ff925aac4e0"
dependencies = [
 "allocator-api2",
 "bumpalo",
 "hashbrown 0.17.2",
 "log",
 "rustc-hash",
 "serde",
 "smallvec",
]

[[package]]
name = "rustc-demangle"
version = "0.1.28"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b74b56ffa8bb2830709a538c2cbcae9aa062db0d2a42563bfb09bdaae44020eb"

[[package]]
name = "rustc-hash"
version = "2.1.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2af34bff64b5830c0d8e220b4e63492bc310b6abc7a97cd7dd4e28899b98ffbf"

[[package]]
name = "rustix"
version = "1.1.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e5e76742e5294153d4dde1207dbec5bdd81eef6fabdc0d2118babadabfd858aa"
dependencies = [
 "bitflags",
 "errno",
 "libc",
 "linux-raw-sys",
 "windows-sys 0.61.2",
]

[[package]]
name = "rustix-linux-procfs"
version = "0.1.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2fc84bf7e9aa16c4f2c758f27412dc9841341e16aa682d9c7ac308fe3ee12056"
dependencies = [
 "once_cell",
 "rustix",
]

[[package]]
name = "rustversion"
version = "1.0.23"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "cf54715a573b99ac80df0bc206da022bcd442c974952c7b9720069370852e21f"

[[package]]
name = "scopeguard"
version = "1.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "94143f37725109f92c262ed2cf5e59bce7498c01bcc1502d7b9afe439a4e9f49"

[[package]]
name = "semver"
version = "1.0.28"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8a7852d02fc848982e0c167ef163aaff9cd91dc640ba85e263cb1ce46fae51cd"
dependencies = [
 "serde",
 "serde_core",
]

[[package]]
name = "serde"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8437a8b4601ee770ce0c773480d21c760ee62f8fd64acfa662c4ab70a984f7a9"
dependencies = [
 "serde_core",
 "serde_derive",
]

[[package]]
name = "serde_core"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "10d1b8f4d9b0d838d1d99669695e4f1624eee663c864b8082bf19e9ee97d9d28"
dependencies = [
 "serde_derive",
]

[[package]]
name = "serde_derive"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b0ae7ca74a3d1f19b1f0505dd53c9be96d8f4b54175516764124da7422cfb85e"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "serde_json"
version = "1.0.157"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc"
dependencies = [
 "itoa",
 "memchr",
 "serde",
 "serde_core",
 "zmij",
]

[[package]]
name = "sha2"
version = "0.10.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a7507d819769d01a365ab707794a4084392c824f54a7a6a7862f8c3d0892b283"
dependencies = [
 "cfg-if",
 "cpufeatures 0.2.17",
 "digest",
]

[[package]]
name = "shlex"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba"

[[package]]
name = "simd-adler32"
version = "0.3.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3a219298ac11a56ea9a6d2120044824d6f01aeb034955e7af7bc16858527deea"

[[package]]
name = "simdutf8"
version = "0.1.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e3a9fe34e3e7a50316060351f37187a3f546bce95496156754b601a5fa71b76e"

[[package]]
name = "siphasher"
version = "1.0.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "54b968a05db2b6e4775083dace666558c5ebb5fce602385006c48dfe8d68454e"

[[package]]
name = "skrifa"
version = "0.49.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a7459fb60888ad9a5f367dd293fa2fb9df142cb451aa6bfd6cd66a7d6a9b739d"
dependencies = [
 "bytemuck",
 "once_cell",
 "read-fonts 0.46.0",
 "smallvec",
 "yoke",
]

[[package]]
name = "skrifa"
version = "0.50.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e85ba678a6023a063d0a78c8770f1c166674ef46af13523d05eff67430f79dfe"
dependencies = [
 "bytemuck",
 "once_cell",
 "read-fonts 0.47.0",
 "smallvec",
 "yoke",
]

[[package]]
name = "slab"
version = "0.4.12"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0c790de23124f9ab44544d7ac05d60440adc586479ce501c1d6d7da3cd8c9cf5"

[[package]]
name = "smallvec"
version = "1.16.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3244542535d5de959d90ec55d1b5ff0fd2bb7b1310223907d5f11932847f7b59"
dependencies = [
 "serde",
]

[[package]]
name = "socket2"
version = "0.6.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6c82ecb6d3ec0fdcb95f7888314ae961077031c05fb6977ed0f27dab5433f17b"
dependencies = [
 "libc",
 "windows-sys 0.61.2",
]

[[package]]
name = "stable_deref_trait"
version = "1.2.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6ce2be8dc25455e1f91df71bfa12ad37d7af1092ae736f3a6cd0e37bc7810596"

[[package]]
name = "syn"
version = "2.0.119"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "872831b642d1a07999a962a351ed35b955ea2cfc8f3862091e2a240a84f17297"
dependencies = [
 "proc-macro2",
 "quote",
 "unicode-ident",
]

[[package]]
name = "syn"
version = "3.0.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79"
dependencies = [
 "proc-macro2",
 "quote",
 "unicode-ident",
]

[[package]]
name = "synstructure"
version = "0.14.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "901704edd0dfe137f1987838ee4f259e4e063c31371bdb423f7ae38ec6f77f02"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "target-lexicon"
version = "0.13.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8c447be3a2abfa84b2d91680c56600bd6b2873866de27b36ec911be705e291da"

[[package]]
name = "termcolor"
version = "1.4.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "06794f8f6c5c898b3275aebefa6b8a1cb24cd2c6c79397ab15774837a0bc5755"
dependencies = [
 "winapi-util",
]

[[package]]
name = "thiserror"
version = "1.0.69"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b6aaf5339b578ea85b50e080feb250a3e8ae8cfcdff9a461c9ec2904bc923f52"
dependencies = [
 "thiserror-impl 1.0.69",
]

[[package]]
name = "thiserror"
version = "2.0.21"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "09e52cb86a36cede5cb101bf8908837b3e4c6e5e59fe7fd85c23fb56200d189e"
dependencies = [
 "thiserror-impl 2.0.21",
]

[[package]]
name = "thiserror-impl"
version = "1.0.69"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4fee6c4efc90059e10f81e6d42c60a18f76588c3d74cb83a0b242a2b6c7504c1"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "thiserror-impl"
version = "2.0.21"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "fe5197923287db20a58125f0bc85c062f7f2c892de97b18c356f9efb14b28524"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "tinystr"
version = "0.8.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "abc840c238154d58f9e86b2792261edfde565a17696e1cda1a449de27979801a"
dependencies = [
 "displaydoc",
 "zerovec",
]

[[package]]
name = "tokio"
version = "1.54.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f7702d3d4e86c25d85d951165f46c3ca888d603a63ed730268bec62f60d67312"
dependencies = [
 "bytes",
 "libc",
 "mio",
 "pin-project-lite",
 "socket2",
 "windows-sys 0.61.2",
]

[[package]]
name = "tracing"
version = "0.1.45"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9261c4c33832b1ab2d4467efefbcb48b616461db0bc85dbbb398ef8058d71e77"
dependencies = [
 "pin-project-lite",
 "tracing-attributes",
 "tracing-core",
]

[[package]]
name = "tracing-attributes"
version = "0.1.32"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a1bf18edb3c3149ac77584ae2b04ad490ff938f9acf35a61296cf105509fef64"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "tracing-core"
version = "0.1.37"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "35ce68ad442924d0ecb5b35745e9f6c4acff2825ebb76cfccafacef9eed5315f"

[[package]]
name = "typenum"
version = "1.20.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "b6f5e870be6c3b371b77fe0ee0bafb859fa4964b4404c27de1d380043c4dda20"

[[package]]
name = "unicode-ident"
version = "1.0.27"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563"

[[package]]
name = "url"
version = "2.5.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f00cd2407bb42c0ef17be88d4cf020f5cceffd121665bac9b8b9493a369b3b1a"
dependencies = [
 "form_urlencoded",
 "idna",
 "percent-encoding",
 "serde",
]

[[package]]
name = "utf8_iter"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "af3bd9d3e571c26fcce9d033b87ea5ab061b8d2ffe9b7a5675d810d68f03edf0"
dependencies = [
 "utf_types",
]

[[package]]
name = "utf_types"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3a3b425286980a367278453f3b6d28cdcb134b574e5a35824a6ff5eebad50bb6"

[[package]]
name = "vello_common"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6d9447018538224861c1bd825471dcc67ffa973c97de666bf6296b72dbb2f166"
dependencies = [
 "bytemuck",
 "fearless_simd",
 "fearless_simd_macros",
 "guillotiere",
 "log",
 "peniko",
 "png",
 "smallvec",
 "thiserror 2.0.21",
]

[[package]]
name = "vello_cpu"
version = "0.4.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5d6b3db720c5d3aa8783cb1c042d8a77142df70bd0f742dc9005f6d6efe33ebf"
dependencies = [
 "bytemuck",
 "fearless_simd",
 "fearless_simd_macros",
 "glifo",
 "hashbrown 0.17.2",
 "png",
 "vello_common",
]

[[package]]
name = "version_check"
version = "0.9.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0b928f33d975fc6ad9f86c8f283853ad26bdd5b10b7f1542aa2fa15e2289105a"

[[package]]
name = "wasi"
version = "0.11.1+wasi-snapshot-preview1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ccf3ec651a847eb01de73ccad15eb7d99f80485de043efb2f370cd654f4ea44b"

[[package]]
name = "wasm-encoder"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ebaca0b540bdb15d195ff34fb23074255948708b8916a11a339ba4513dc61906"
dependencies = [
 "leb128fmt",
 "wasmparser",
]

[[package]]
name = "wasm-metadata"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5d1880dd9a848aa68f387966256c34ad49abb4607e3cfa35720d2723d0591cd3"
dependencies = [
 "anyhow",
 "indexmap",
 "wasm-encoder",
 "wasmparser",
]

[[package]]
name = "wasmparser"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c5ff8685b587722894b6f25958fc608d315b93b8d23647bfb567664e7006d757"
dependencies = [
 "bitflags",
 "hashbrown 0.17.2",
 "indexmap",
 "semver",
 "serde",
]

[[package]]
name = "wasmprinter"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8b03c8f270f3f384f70f42869b5ff7f6253fe4f0aa8590f7edd332c1943e5f51"
dependencies = [
 "anyhow",
 "termcolor",
 "wasmparser",
]

[[package]]
name = "wasmtime"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3059629769d95e301589c3211149aa64f76e5792556e0b6dad5d45c9c62cb1d8"
dependencies = [
 "addr2line",
 "async-trait",
 "bitflags",
 "bumpalo",
 "cc",
 "encoding_rs",
 "futures",
 "libc",
 "log",
 "mach2",
 "memfd",
 "object",
 "once_cell",
 "postcard",
 "pulley-interpreter",
 "rustix",
 "semver",
 "serde",
 "serde_derive",
 "smallvec",
 "target-lexicon",
 "wasmparser",
 "wasmtime-environ",
 "wasmtime-internal-component-macro",
 "wasmtime-internal-component-util",
 "wasmtime-internal-core",
 "wasmtime-internal-cranelift",
 "wasmtime-internal-fiber",
 "wasmtime-internal-jit-debug",
 "wasmtime-internal-jit-icache-coherence",
 "wasmtime-internal-unwinder",
 "wasmtime-internal-versioned-export-macros",
 "windows-sys 0.61.2",
]

[[package]]
name = "wasmtime-environ"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f25844ee95522f697b1fa2c5ed6c4fd6962e35388de10c1267b29967a9b0f46e"
dependencies = [
 "anyhow",
 "cpp_demangle",
 "cranelift-bforest",
 "cranelift-bitset",
 "cranelift-entity",
 "gimli",
 "hashbrown 0.17.2",
 "indexmap",
 "log",
 "object",
 "postcard",
 "rustc-demangle",
 "semver",
 "serde",
 "serde_derive",
 "sha2",
 "smallvec",
 "target-lexicon",
 "wasm-encoder",
 "wasmparser",
 "wasmprinter",
 "wasmtime-internal-component-util",
 "wasmtime-internal-core",
]

[[package]]
name = "wasmtime-internal-component-macro"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9def04a9272e11a13f4dd579d784d681470f84739cb8b778d130eba5dd6efcba"
dependencies = [
 "anyhow",
 "proc-macro2",
 "quote",
 "syn 2.0.119",
 "wasmtime-internal-component-util",
 "wasmtime-internal-wit-bindgen",
 "wit-parser",
]

[[package]]
name = "wasmtime-internal-component-util"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "357ba204c96ff48acd8597d18dad31aba5a5f5f438838d6df81aa74b6cbf4791"

[[package]]
name = "wasmtime-internal-core"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5f3e8ce1ba03e2bb9514396f51c5379f01d3c8713664b3dc90f5484ed8c62eaf"
dependencies = [
 "hashbrown 0.17.2",
 "libm",
 "serde",
]

[[package]]
name = "wasmtime-internal-cranelift"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "32ed8e8f8dc058693c6257e732544a64038d329c2c14e433a9560fa1f20ea6b5"
dependencies = [
 "cranelift-codegen",
 "cranelift-control",
 "cranelift-entity",
 "cranelift-frontend",
 "cranelift-native",
 "gimli",
 "itertools",
 "log",
 "object",
 "pulley-interpreter",
 "smallvec",
 "target-lexicon",
 "thiserror 2.0.21",
 "wasmparser",
 "wasmtime-environ",
 "wasmtime-internal-core",
 "wasmtime-internal-unwinder",
 "wasmtime-internal-versioned-export-macros",
]

[[package]]
name = "wasmtime-internal-fiber"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f4b74a1f1a89f159db012ba8453e0b542444bd49b7c2d9a419fd2d6c552d0fce"
dependencies = [
 "cc",
 "libc",
 "rustix",
 "wasmtime-environ",
 "wasmtime-internal-versioned-export-macros",
 "windows-sys 0.61.2",
]

[[package]]
name = "wasmtime-internal-jit-debug"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5ee2ad6f8cadcac1f8478099aef284afdbb089d1bc4b3e0c64e7270a47d33d8a"
dependencies = [
 "cc",
 "wasmtime-internal-versioned-export-macros",
]

[[package]]
name = "wasmtime-internal-jit-icache-coherence"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "435d8bd2dea07593271c9869b5e968be7a1afbe936b20447061d3f7262e1032f"
dependencies = [
 "libc",
 "wasmtime-internal-core",
 "windows-sys 0.61.2",
]

[[package]]
name = "wasmtime-internal-unwinder"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7d324ca6683cfc1c92638f8a4431324173c19d0571f78c76be35987a0531b798"
dependencies = [
 "cranelift-codegen",
 "log",
 "object",
 "wasmtime-environ",
]

[[package]]
name = "wasmtime-internal-versioned-export-macros"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f27097b3202522e4690c4c5cbc538d28aab6dd4ab7a6121da95144d8d14e3d14"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 2.0.119",
]

[[package]]
name = "wasmtime-internal-wit-bindgen"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f8791ea51c28020e9379ddafe35d694a419a8af137eb7c9c097770275fcb25f5"
dependencies = [
 "anyhow",
 "bitflags",
 "heck",
 "indexmap",
 "wit-component",
 "wit-parser",
]

[[package]]
name = "wasmtime-wasi"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2490a6df8e530318767aedde70146540080c1b8ec2f57dfb412f8f41669d10fb"
dependencies = [
 "async-trait",
 "bitflags",
 "bytes",
 "cap-primitives",
 "futures",
 "rand",
 "rustix",
 "rustix-linux-procfs",
 "thiserror 2.0.21",
 "tokio",
 "tracing",
 "url",
 "wasmtime",
 "wasmtime-wasi-io",
 "wiggle",
 "windows-sys 0.61.2",
 "winx",
]

[[package]]
name = "wasmtime-wasi-io"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7bc5332e7c0d23b645c5d263045aead826f4adf37a057caceb42a68672b64705"
dependencies = [
 "async-trait",
 "bytes",
 "futures",
 "tracing",
 "wasmtime",
]

[[package]]
name = "wast"
version = "35.0.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2ef140f1b49946586078353a453a1d28ba90adfc54dde75710bc1931de204d68"
dependencies = [
 "leb128",
]

[[package]]
name = "wiggle"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "50da4a6e0eb59b6c4bed4ceb5be640076332a160d4d44b47f1c4bd437099ee98"
dependencies = [
 "bitflags",
 "thiserror 2.0.21",
 "tracing",
 "wasmtime",
 "wasmtime-environ",
 "wiggle-macro",
]

[[package]]
name = "wiggle-generate"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3b27cfd943fb19bff30db096be5a431fb4472975115afa81f56c6f1d64142517"
dependencies = [
 "heck",
 "proc-macro2",
 "quote",
 "syn 2.0.119",
 "wasmtime-environ",
 "witx",
]

[[package]]
name = "wiggle-macro"
version = "48.0.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "781001d3dd795e8f88e491154019dddb06f6a314fa96140067822ac201e91d95"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 2.0.119",
 "wiggle-generate",
]

[[package]]
name = "winapi-util"
version = "0.1.11"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c2a7b1c03c876122aa43f3020e6c3c3ee5c05081c9a00739faf7503aeba10d22"
dependencies = [
 "windows-sys 0.61.2",
]

[[package]]
name = "windows-link"
version = "0.2.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f0805222e57f7521d6a62e36fa9163bc891acd422f971defe97d64e70d0a4fe5"

[[package]]
name = "windows-link"
version = "0.101.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f4e57b2aae53a240c62b65069a63eaf8d5fa747f5d0d8e670c5210a98847bce4"

[[package]]
name = "windows-sys"
version = "0.61.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ae137229bcbd6cdf0f7b80a31df61766145077ddf49416a728b02cb3921ff3fc"
dependencies = [
 "windows-link 0.2.1",
]

[[package]]
name = "windows-sys"
version = "0.101.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "eed2df9f5f458664c87437f6758f0d93085b06433bf66b2b84c23c19f3d2012c"
dependencies = [
 "windows-link 0.101.0",
]

[[package]]
name = "winx"
version = "0.36.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "18e241e21bf0690cf99541caedf959c02c24f36f0bafec8f142ed4e6505ba774"
dependencies = [
 "bitflags",
 "windows-sys 0.101.0",
]

[[package]]
name = "wit-component"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1c96b3cea6838dbea55173baa56991fcb087896c321b0a770db201e5a0bd3506"
dependencies = [
 "anyhow",
 "bitflags",
 "indexmap",
 "log",
 "serde",
 "serde_derive",
 "serde_json",
 "wasm-encoder",
 "wasm-metadata",
 "wasmparser",
 "wit-parser",
]

[[package]]
name = "wit-parser"
version = "0.254.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "22672d61bfb9df46a16b46ce38522293aee1cc4749fc84a3464ce4083b3d5fd6"
dependencies = [
 "anyhow",
 "hashbrown 0.17.2",
 "id-arena",
 "indexmap",
 "log",
 "semver",
 "serde",
 "serde_derive",
 "serde_json",
 "unicode-ident",
 "wasmparser",
]

[[package]]
name = "witx"
version = "0.9.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "e366f27a5cabcddb2706a78296a40b8fcc451e1a6aba2fc1d94b4a01bdaaef4b"
dependencies = [
 "anyhow",
 "log",
 "thiserror 1.0.69",
 "wast",
]

[[package]]
name = "writeable"
version = "0.6.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3ad82d2a33cdc9674dc7465672f271e096168fcdbe0f799d9e6db8c5892679dc"

[[package]]
name = "yoke"
version = "0.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "417ef3fcf6c300b7dbd25c85531a746931c02ad536f3cf4786ed1e88223340b3"
dependencies = [
 "stable_deref_trait",
 "yoke-derive",
 "zerofrom",
]

[[package]]
name = "yoke-derive"
version = "0.8.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ec8ebde2db3681e8c9980cc27822030e68752690ddfa9473e739aeb4dbde6d71"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
 "synstructure",
]

[[package]]
name = "zerofrom"
version = "0.1.8"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0ec05a11813ea801ff6d75110ad09cd0824ddba17dfe17128ea0d5f68e6c5272"
dependencies = [
 "zerofrom-derive",
]

[[package]]
name = "zerofrom-derive"
version = "0.1.8"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f75b4683f6c7f45248d4d64056a24298c6281e0993356d7d1b4a1a962ef10d4a"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
 "synstructure",
]

[[package]]
name = "zerotrie"
version = "0.2.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4ea269c3bd32f0a32c321907a2ae912ba6f4649bb0fc764a15627e99a7095a3f"
dependencies = [
 "displaydoc",
 "yoke",
 "zerofrom",
]

[[package]]
name = "zerovec"
version = "0.11.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f58a2799cfe9a1670c7ea8edbd52ef8edb93cb37a7f83bf31ba9e35d9dae6a40"
dependencies = [
 "yoke",
 "zerofrom",
 "zerovec-derive",
]

[[package]]
name = "zerovec-derive"
version = "0.11.7"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c3743ddbf47738d929cd1ae2e199d40d0162979dfe31aef8ae646d2bf00bf97a"
dependencies = [
 "proc-macro2",
 "quote",
 "syn 3.0.10",
]

[[package]]
name = "zlib-rs"
version = "0.6.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7e4ed0bf7436019eef56a2c8f4a7a7b420b63852ef94040b93a82877682feb14"

[[package]]
name = "zmij"
version = "1.0.23"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b"

[[package]]
name = "zune-core"
version = "0.5.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3514e5fd6f1c692bc739bae3db0800e91556c305919b06c4d757f69be1da4453"

[[package]]
name = "zune-jpeg"
version = "0.5.17"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6eb1cee40a2340f6da285a47e41ff72a40a3a62b23ded56a1612683014489165"
dependencies = [
 "zune-core",
]
```

## Appendix B. Fixtures

None is committed. Downloaded ones are pinned to a commit or a version. Generated ones come from
`make.py` below (Python 3.14.4, zlib 1.3.1; it is deterministic: a second run produced the same
bytes).

```zsh
cd $H/fixtures
P=https://raw.githubusercontent.com/mozilla/pdf.js/79cabe3657648676ceaeb76d3677fd1abff73e77/test/pdfs
for f in perf_images_jpeg_large perf_codecs_jbig2 perf_images_scan_bilevel tracemonkey; do
  curl -sfLo $f.pdf $P/$f.pdf
done
curl -sfLo attention-1706.03762v7.pdf https://arxiv.org/pdf/1706.03762v7
python3 -I make.py
sha256sum *.pdf
```

| File | Source | Bytes | SHA-256 |
|---|---|---|---|
| `attention-1706.03762v7.pdf` | arXiv 1706.03762v7 (https://arxiv.org/pdf/1706.03762v7): the text page (index 1) and the figure page (index 13) | 2,215,244 | `bdfaa68d8984f0dc02beaca527b76f207d99b666d31d1da728ee0728182df697` |
| `perf_images_jpeg_large.pdf` | pdf.js `test/pdfs/` at `79cabe36`: the photo page | 1,431,555 | `d525f5852cff16a1003f644bc9558e07e0002e0e7cddddc6503ca5033316c60a` |
| `perf_codecs_jbig2.pdf` | pdf.js `test/pdfs/` at `79cabe36`: the scan page | 9,909 | `c7cdfb036282939f6a5461d67c34c895910856266c598f118cc41c9b7ca1d82e` |
| `tracemonkey.pdf` | pdf.js `test/pdfs/` at `79cabe36`: memory, text, mutation input | 1,016,315 | `3662ff519e485810520552bf301d8c3b2b917fd2f83303f4965d7abed367e113` |
| `perf_images_scan_bilevel.pdf` | pdf.js `test/pdfs/` at `79cabe36`: mutation input | 124,234 | `3fabd640596805188db89117c50613e1897502329ac16ac4cab8a1049fb86ad8` |
| `long-500.pdf` | `make.py`, `long_document`: the 500-page document | 282,652 | `d0f13d44d844d016ef1694475db9ae6d2c93aad2cc0cdb7304bc898adb56c12d` |
| `hostile-deep-arrays.pdf` | `make.py`, `deep_arrays` | 2,000,467 | `7eedfb005fb117162087c9f209c4e037bbf89f9d02d4b3c7b5a94c996e9235fa` |
| `control-deep-arrays-100.pdf` | `make.py`, `deep_arrays(100)`: the control | 663 | `0b9bfd4970ed0d557ba8d9f4d8a5b222e5e633e38d590adcd8eeaed9be7dab11` |
| `hostile-deep-content.pdf` | `make.py`, `deep_content` | 6,327 | `bdfdacb3fc71a101841c64a42a8c78ac922ada27492afd842e909788a016df33` |
| `hostile-deep-forms.pdf` | `make.py`, `deep_forms` | 17,278,312 | `23700b3e66d28b0bf492ea69f623399ae64263192715557128d77131253849e8` |
| `hostile-deep-laughs.pdf` | `make.py`, `laughs` | 2,903 | `71ce4b9e3ff97cfdfb09e0e474a6abd3ef9e9ba284ab7c91f91f30c64f96328c` |
| `hostile-huge-image-flate.pdf` | `make.py`, `huge_image_flate` | 711 | `2b62870c09593bec21994fb9d95497cd4800819c825b7803c708734623807dcf` |
| `hostile-huge-image-jpeg.pdf` | `make.py`, `huge_image_jpeg` | 1,851 | `4cff814e1a8648cdaa505a37eeab7836af2c063b950d52da9d25409be45884a5` |
| `hostile-bomb-content.pdf` | `make.py`, `bomb_content` | 1,044,114 | `fd09ef36892924c8439d3efcbcb7d51649ce11aeb58d557663a1699f231d7a52` |
| `hostile-bomb-image.pdf` | `make.py`, `bomb_image` | 783,426 | `7e8d82f317f2c6e93de9e4b2fa5534ba686010b6aeff5243b3d4b34c10ca7132` |
| `hostile-bomb-nested.pdf` | `make.py`, `bomb_nested` | 722 | `e4002e4c99dbaaaa0e46e93cc6186c9797567a43d5d49a74e8d2123e24fc66a1` |

`make.py` itself: SHA-256 `174c993d92af412ea72270154c404cd7a46d24b7a6310ccfe8ddcc72b47eeed9`.

### `fixtures/make.py`

```python
#!/usr/bin/env python3
"""Generates the spike's synthetic fixtures into the current directory: a 500-page text
document and the crafted hostile files. Deterministic: the same bytes on every run."""

import zlib


def pdf(objects):
    """A PDF from `objects` (bytes bodies, object 1 = catalog), with a correct xref."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


def stream(dict_body, data):
    return b"<< " + dict_body + b" /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"


def one_page(content, resources=b"<< >>", extra=()):
    """Catalog, pages, one Letter page with `content` (object 4), then `extra` objects (5...)."""
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources " + resources
        + b" /Contents 4 0 R >>",
        content,
        *extra,
    ])


FONT = b"<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"


def long_document(pages=500):
    """`pages` Letter pages of Helvetica text, 50 lines each, shared font resources."""
    objs = [b"<< /Type /Catalog /Pages 2 0 R >>", None, FONT]
    kids = []
    words = b"lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor".split()
    for p in range(pages):
        lines = []
        for l in range(50):
            text = b" ".join(words[(p + l + k) % len(words)] for k in range(12))
            lines.append(b"(%d.%d %s) Tj 0 -14 Td" % (p + 1, l + 1, text))
        content = b"BT /F1 10 Tf 72 740 Td " + b" ".join(lines) + b" ET"
        content_id = len(objs) + 1
        objs.append(stream(b"/Filter /FlateDecode", zlib.compress(content, 9)))
        page_id = len(objs) + 1
        objs.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources 3 0 R"
                    b" /Contents %d 0 R >>" % content_id)
        kids.append(b"%d 0 R" % page_id)
    objs[1] = b"<< /Type /Pages /Kids [" + b" ".join(kids) + b"] /Count %d >>" % pages
    return pdf(objs)


def deep_arrays(depth=1_000_000):
    """The page dictionary holds, inline, an entry nested `depth` arrays deep. Reading the page
    tree parses that dictionary, and parsing it skips over the entry, which is where
    hayro-syntax's nesting limit applies."""
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >>"
        b" /Contents 4 0 R /Deep " + b"[" * depth + b"]" * depth + b" >>",
        stream(b"", b"0 0 m 100 100 l S"),
    ])


def deep_content(depth=1_000_000):
    """A content stream of `depth` nested `q` and inline arrays (interpreter recursion)."""
    body = b"q " * depth + b"[" * depth + b"]" * depth + b" pop " + b"Q " * depth
    return one_page(stream(b"/Filter /FlateDecode", zlib.compress(body, 9)))


def deep_forms(depth=100_000):
    """`depth` Form XObjects, each drawing the next, the last drawing the first (a cycle)."""
    extra = []
    first = 5
    for i in range(depth):
        nxt = first + (i + 1) % depth
        extra.append(stream(
            b"/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /XObject << /X %d 0 R >> >>" % nxt,
            b"/X Do"))
    return one_page(stream(b"", b"/X Do"), b"<< /XObject << /X 5 0 R >> >>", extra)


def laughs(levels=4, fanout=100):
    """Form XObjects `levels` deep, each drawing the next `fanout` times: 100^4 = 10^8 rectangles
    from a few hundred bytes (deep nesting by breadth; within any depth limit)."""
    extra = []
    for i in range(levels):
        body = (b"/X Do " * fanout) if i < levels - 1 else b"0 0 1 1 re f"
        res = b"<< /XObject << /X %d 0 R >> >>" % (6 + i) if i < levels - 1 else b"<< >>"
        extra.append(stream(b"/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources " + res, body))
    return one_page(stream(b"", b"/X Do"), b"<< /XObject << /X 5 0 R >> >>", extra)


def huge_image_flate(w=60000, h=60000):
    """An RGB image declaring 60000x60000 (10.8 GB decoded) over a few bytes of Flate data."""
    img = stream(b"/Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB"
                 b" /BitsPerComponent 8 /Filter /FlateDecode" % (w, h), zlib.compress(b"\x80" * 4096))
    return one_page(stream(b"", b"q 612 0 0 792 0 0 cm /Im Do Q"), b"<< /XObject << /Im 5 0 R >> >>", [img])


def huge_image_jpeg(w=65500, h=65500):
    """A baseline JPEG header declaring 65500x65500 (12.9 GB decoded), with almost no data."""
    def seg(marker, body):
        return b"\xff" + bytes([marker]) + (len(body) + 2).to_bytes(2, "big") + body
    dqt = seg(0xDB, b"\x00" + bytes([1] * 64))
    sof = seg(0xC0, b"\x08" + h.to_bytes(2, "big") + w.to_bytes(2, "big") + b"\x01\x01\x11\x00")
    # One DC table with one code, one AC table with one code (EOB): every block is flat.
    dht_dc = seg(0xC4, b"\x00" + bytes([1] + [0] * 15) + b"\x00")
    dht_ac = seg(0xC4, b"\x10" + bytes([1] + [0] * 15) + b"\x00")
    sos = seg(0xDA, b"\x01\x01\x00\x00\x3f\x00")
    jpeg = b"\xff\xd8" + dqt + sof + dht_dc + dht_ac + sos + b"\x00" * 1024 + b"\xff\xd9"
    img = stream(b"/Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceGray"
                 b" /BitsPerComponent 8 /Filter /DCTDecode" % (w, h), jpeg)
    return one_page(stream(b"", b"q 612 0 0 792 0 0 cm /Im Do Q"), b"<< /XObject << /Im 5 0 R >> >>", [img])


def bomb_content(size=1 << 30):
    """A content stream that inflates to 1 GiB of spaces from about 1 MiB."""
    c = zlib.compressobj(9)
    chunk = b" " * (1 << 20)
    data = b"".join(c.compress(chunk) for _ in range(size >> 20)) + c.flush()
    return one_page(stream(b"/Filter /FlateDecode", data))


def bomb_image(w=16384, h=16384):
    """An RGB image whose Flate data really inflates to its 768 MiB (16384x16384x3)."""
    c = zlib.compressobj(9)
    row = b"\x00" * (w * 3)
    data = b"".join(c.compress(row) for _ in range(h)) + c.flush()
    img = stream(b"/Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB"
                 b" /BitsPerComponent 8 /Filter /FlateDecode" % (w, h), data)
    return one_page(stream(b"", b"q 612 0 0 792 0 0 cm /Im Do Q"), b"<< /XObject << /Im 5 0 R >> >>", [img])


def bomb_nested(levels=3):
    """A content stream Flate-compressed `levels` times (/Filter array): about 1 GiB at the end."""
    data = b" " * (1 << 30)
    c = zlib.compressobj(9)
    data = b"".join(c.compress(data[i:i + (1 << 24)]) for i in range(0, len(data), 1 << 24)) + c.flush()
    for _ in range(levels - 1):
        data = zlib.compress(data, 9)
    filters = b"[" + b" /FlateDecode" * levels + b" ]"
    return one_page(stream(b"/Filter " + filters, data))


FILES = {
    "long-500.pdf": long_document,
    "hostile-deep-arrays.pdf": deep_arrays,
    # The same at a depth under the limit: the control that shows the limit is what differs.
    "control-deep-arrays-100.pdf": lambda: deep_arrays(100),
    "hostile-deep-content.pdf": deep_content,
    "hostile-deep-forms.pdf": deep_forms,
    "hostile-deep-laughs.pdf": laughs,
    "hostile-huge-image-flate.pdf": huge_image_flate,
    "hostile-huge-image-jpeg.pdf": huge_image_jpeg,
    "hostile-bomb-content.pdf": bomb_content,
    "hostile-bomb-image.pdf": bomb_image,
    "hostile-bomb-nested.pdf": bomb_nested,
}

if __name__ == "__main__":
    for name, make in FILES.items():
        with open(name, "wb") as f:
            f.write(make())
        print(name)
```
