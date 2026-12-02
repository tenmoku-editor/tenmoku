---
task_uid: "01m7th4g15fj5nerxzgpv86xzv"
task: "T699"
rev: 5
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "notebook_images_tests::png_event_makes_a_reserve_block_and_draws_over_it: a fake kernel `image` event produces a HostBlockKind::Reserve block with aspect-correct rows capped at 24 and the pane layer draws the decoded image inside its clip; text rows before and after keep emission order."
    required: true
    manual: false
  - id: "C2"
    text: "notebook_images_tests::oversized_and_broken_images_are_refused: a PNG whose IHDR says over 8192 x 8192 is never decoded, a corrupt PNG shows `Image could not be shown`, more than 20 images or one over 8 MiB drop with a note."
    required: true
    manual: false
  - id: "C3"
    text: "notebook_images_tests::clear_outputs_drops_decoded_images: the live decoded image count is back to zero after notebook.clear_outputs and after a restart."
    required: true
    manual: false
  - id: "C4"
    text: "notebook_images_tests::display_png_bytes_through_the_real_kernel: `display(\u003cpng bytes\u003e)` and an object with _repr_png_ come back as image events, anything else as a result repr."
    required: true
    manual: false
  - id: "C5"
    text: "notebook_images_tests::matplotlib_figures_become_images_when_installed: with matplotlib importable, plt.plot then end of cell yields one PNG and the figure is closed; the test prints that it ran, and when matplotlib is absent only this test is skipped, never the others."
    required: true
    manual: false
  - id: "C6"
    text: "The kernel never imports matplotlib itself: a cell that does not import it starts no import (asserted by sys.modules in a kernel test)."
    required: true
    manual: false
---

# Notebook cells III: images under a cell, matplotlib PNG and display() of PNG bytes (Mac T1981)

# Notebook cells III: images under a cell (matplotlib PNG, `display` of PNG bytes)

Phase 3 of 3 of "Python notebook cells in a plain .py file". Depends on nb2 (headers, output blocks). Text and error outputs already work; this adds images.

## Kernel side (`notebook_kernel.py`, nb1's file)
- Before running the first cell the kernel sets `MPLBACKEND=agg` in its own environment (unless the user's environment already sets one that is not interactive), and, after each cell ends, if `matplotlib.pyplot` is already in `sys.modules`, for every open figure (`plt.get_fignums()`) saves it as PNG (`dpi` as set, `bbox_inches="tight"`) into memory and emits `{"id":N,"kind":"image","mime":"image/png","b64":"..."}` then closes the figure (as Jupyter's inline backend does). `plt.show()` emits the open figures at once and closes them. Never import matplotlib ourselves: no matplotlib, no figures, no cost.
- A tiny `display(obj)` the namespace gets: bytes starting with the PNG signature, or an object with `_repr_png_()` (PIL images, many libraries), emit an `image` event; anything else falls back to its `repr` as a `result`. JPEG and SVG are out of scope (later).
- Caps: one image over 8 MiB or a cell run with more than 20 images drops the extra with a one-line stream note; the host decodes defensively (below).

## Host side
- `HostBlockKind::Reserve` blocks (see `fe-gpui/src/view/host.rs`, `reserved_blocks()`) with the pane drawing the image over them as the editor lays them out: the pattern is `peek.rs` `layer`, which draws a widget over the reserve block and clips to `ReservedBlock::clip`. Height: the image's pixel height at the editor's scale, capped to `MAX_IMAGE_ROWS` (24 rows) and the width to the text area; the aspect ratio is kept; a bigger image shows scaled down, and a click opens it full size in an image tab (`fe-gpui/src/image_viewer.rs` reads files from a path; it does not take bytes. Do not write to disk: a click copies the image to the clipboard, and the hand-in says so).
- Decode as `image_viewer.rs` does (GPUI's decoders on the background executor, reusing its `MAX_BYTES` and `MAX_PIXELS` limits); a PNG that fails to decode shows `Image could not be shown` as a text row; decompression bombs are refused by checking the PNG's IHDR width and height first (cap 8192 x 8192).
- Images and text outputs of one cell keep their emission order in one block list (text rows, then an image block, then more text rows).
- Clear outputs, restart and stale marking from nb2 apply to image blocks too; the decoded images are dropped with the output (a test counts live decoded images before and after `notebook.clear_outputs`).

## Linux
The tests do not need matplotlib: a fake kernel line stream feeds `image` events with a small generated PNG, and one kernel test runs `display(b"\x89PNG...")` through the real kernel script. A matplotlib test runs only when `python3 -c "import matplotlib"` succeeds and says so in its output when it does not (the criteria below name which asserts need it).

## Not here
SVG, JPEG, HTML, widgets, interactive figures, saving an image to a file from the block.

## Helium filing note

- Lent from the Mac as y151, the user's request (notebook cells NB1-NB3, test coverage COV1-COV3, reading mode).
- **Never touch crates/fe-workbench/src/lsp_consent*.rs** (Mac T1978 and T1701 own it).
- linux-ok: headless tests. The macOS gate runs when the batch lands on the Mac.
- Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Golden and pin tests: a new setting changes the settings schema/template goldens, settings_model.rs and the
  l10n files; a new command changes typed_command_ids_tests.rs and command_catalog_tests.rs; a new binding can
  break binding-count tests in fe-gpui. The lead pre-added the ones it knew of. If another golden or pin
  fails, widen your scope with `rgt task respec --scope` (it replaces the list, so pass the whole list) before
  you finish, and say why in the spec's Implementation notes.
- Workbench-wide settings reach live state only through workbench_root.rs reload_settings; per-editor fields
  ride EditorView::set_wrap_settings/apply_settings. If you need a file that's out of scope for that, respec first.
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if anything in the criteria can't be met as written.
- **matplotlib is not installed on helium**, so C5 would only skip here. Before you finish, ask the lead how to show C5 ran (e.g. a venv inside your worktree); don't rely on the skip.

## Implementation notes

- Scope widened by respec: `notebook_kernel.rs` (the `image` message and
  `KernelEvent::Image`), `pane.rs` (the draw layer, one line), `lens.ftl`
  (four strings), `Cargo.toml` and `Cargo.lock` (`base64`), and
  `notebook_tests.rs` (its fixture helpers made `pub(crate)` for reuse).
- Reused: `HostBlockKind::Reserve`/`reserved_blocks()` and the `peek.rs`
  layer pattern, `notebook_tests` `Fixture`/`open`/`until`/`dispatch`, the
  existing output block ids and `CellState` layout, GPUI's PNG decoder
  (`gpui::Image::to_image_data`) rather than a second `image` dependency.
- Not shared: fe-gpui's `image_viewer.rs` `MAX_BYTES`/`MAX_PIXELS` are
  `pub(crate)`; the host uses 8 MiB and 8192 a side (under its pixel cap).
- Click copies the image to the clipboard as a PNG (no image tab from bytes,
  nothing written to disk), as the spec says.
- C3 after a restart: the output is kept, stale, and its image blocks become
  a text row, so no decoded picture is alive.
- C4 and C6 are checked through the real kernel in the workbench fixture,
  not through `notebook_kernel_tests` (its helpers are private and out of
  scope); C5 ran with matplotlib 3.11.2 in a venv in the worktree.
- Review round 1: decoded pictures are released as their output goes
  (`notebook_images::release`, called from the hub on clear, restart, rerun,
  a closed tab or editor), not at the next draw; a tab the pane lets go of
  (closed editors are kept for reopen) forgets its outputs. The layer sizes,
  draws, clips and hit-tests against the text area, from
  `EditorView::drawn_gutter().text_left` (a `#[doc(hidden)]` accessor; a real
  text-bounds accessor on `ReservedBlock` in fe-gpui is a follow-up). The
  pyplot `show` hook is a `sys.meta_path` finder wrapping pyplot's own load,
  so any import path patches it, and nothing imports matplotlib. C1 and C2
  feed generated `image` events through a fake interpreter (`.venv/bin/python`
  in the test root) that speaks the kernel protocol; C4 and C6 use the real
  kernel.
- C5 evidence (matplotlib is not on helium; a venv with matplotlib 3.11.2
  sits untracked in `target-t699/venv`; the test runs `python3` from `PATH`):

  ```
  PATH=$PWD/target-t699/venv/bin:$PATH CARGO_TARGET_DIR=$PWD/target-t699 \
    cargo test -p fe-workbench --lib notebook_images_tests -- --nocapture
  matplotlib_figures_become_images_when_installed: matplotlib found, running
  test notebook_images_tests::matplotlib_figures_become_images_when_installed ... ok
  test result: ok. 10 passed; 0 failed; 0 ignored
  ```

  The other nine tests run, none skipped. The Mac re-checks C5.
